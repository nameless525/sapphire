//! Textures (M1 A2): texture classes as typed import settings, their cook rules per target,
//! and the cook from a [`SourceImage`] to a KTX2 [`Texture`].
//!
//! A texture's sidecar names its class (`importer: Texture((class: Normal(())))`); new PNG and
//! TGA sources default to [`TextureClass::Color`], EXR sources to [`TextureClass::Hdr`]. The
//! class decides how the source's integer samples are read ([`Transfer`]), how mips combine
//! ([`MipFilter`]) and the format per cook:
//!
//! | Class | Integer source | `desktop` | `mobile` | Mips | Logical channels |
//! |---|---|---|---|---|---|
//! | Color | sRGB | BC7 sRGB | ASTC sRGB, 4×4 by default | alpha-weighted | RGBA |
//! | Normal | linear | BC5 | ASTC, 4×4 by default (swizzle `ra01`) | renormalized | X, Y |
//! | Mask, 1 / 2 / 3–4 channels | linear | BC4 / BC5 / BC7 | ASTC (`r001` / `ra01` / —) | data | the first 1–4 |
//! | Ramp | sRGB | RGBA8 sRGB | RGBA8 sRGB | none unless asked | RGBA |
//! | ILM | linear | BC7 | ASTC 4×4 | data | RGBA |
//! | SDF, 1 / 2 channels | linear | R16 or R8 / RG16 or RG8 | R8 / RG8 | data | R and G as 1 (swizzle `r101`) / R, G |
//! | HDR | sRGB | BC6H | RGB9E5 or RGBA16F | data | RGB(A), clamped to `[0, 65504]` |
//!
//! - **Color alpha is coverage:** mips weight color by it, so color under transparent texels
//!   doesn't bleed into visible ones. Textures whose alpha holds data are masks or ILM maps.
//! - **Ramps are never block-compressed:** compression bands their gradients, and a 256 × N
//!   ramp is small (spec §3.4). They get no mips unless asked, because rows are separate
//!   materials and mips would blend them.
//! - **ILM maps** are data, so BC7 runs without perceptual weighting, and ASTC is fixed at 4×4
//!   (spec §5.27).
//! - **SDF face maps** are 16-bit on desktop by default, since the face shadow sweeps through
//!   their whole range, and 8-bit on mobile (spec §5.27), where 16-bit normalized formats
//!   aren't guaranteed. A two-channel map holds the horizontal and vertical thresholds (A7);
//!   a one-channel map's swizzle reads G as 1, the threshold of a texel no rising light
//!   shadows, so the face shader treats both alike (C3).
//! - **HDR** has no ASTC on mobile: ctt has no HDR ASTC encoder (its issue #74), and ASTC
//!   HDR isn't guaranteed on phones either. RGB9E5 (the default) is 4 bytes per texel and has
//!   no alpha; RGBA16F keeps alpha at twice the size.
//! - **Normal maps** store X and Y in `[0, 1]` and the shader rebuilds Z. The cook reads X and
//!   Y the same way, rebuilds Z, and averages and renormalizes the full vectors, so mips are
//!   unit normals. `flip_y` converts DirectX-convention (`-Y`) maps to glTF's `+Y`.
//! - **Logical channels** are what a material samples after applying the texture's swizzle:
//!   ASTC stores two channels as luminance plus alpha, and the swizzle undoes that, so both
//!   cooks read the same. A class that packs channels takes the source's logical channels in
//!   order ([`ChannelLayout::logical`]): an RGB mask's three, a gray + alpha mask's two.
//!
//! Block-compressed textures need sizes that are whole blocks (multiples of 4, or of the ASTC
//! block), which WebGPU requires of level 0; other sizes fail the cook with that reason.
//!
//! # Tails and levels (M5 M3)
//!
//! A texture of a class that [streams](TextureClass::streams) (color, normal, mask, HDR) with mips
//! splits into a **tail** and its **levels** above it: the tail, the source's own asset, is a whole
//! KTX2 holding the levels from its top down, and each level above it is an asset of its own
//! (`.smip`, `sapphire_assets::texture_level`), beside the texture's (`albedo.mip0.smip`). The tail's
//! top is the first level of 128 px or less on its longer side, or a larger one where no smaller
//! level can be a texture's top: one whose size is whole blocks, with block × 2^k dividing both of the
//! base's sides (M5 M0; `sapphire_assets::texture::tail_top`). A texture already that small, or with
//! no mips, stays whole. The cook plans the split from the source's header ([`planned_levels`]),
//! before anything cooks, and the chain it cooks must split the same way. Tail and levels together
//! are the chain a whole cook writes, level for level ([`CookedTexture::tail`],
//! [`CookedTexture::level`]). Ramps, ILM and SDF maps stay whole: they decide a character's tones.
//!
//! # Size per cook (M5 M1)
//!
//! A sidecar can cap the size a cook stores, its longer side in texels ([`MaxSize`]):
//!
//! ```ron
//! importer: Texture((
//!     class: Color((mips: true, astc_block: B4x4)),
//!     max_size: (desktop: None, mobile: Some(1024)),
//! )),
//! ```
//!
//! The cook builds the source's whole mip chain as always, then drops its top levels until the
//! longer side is at most the cap, so every level it keeps is byte for byte that level of an
//! uncapped cook: no second filter ever resizes a texture. A cap at or over the source's size
//! changes nothing, and neither does a cap on the other cook. The level a cap lands on becomes the
//! texture's top, so it must be whole blocks as any top must; a texture over its cap with no mips
//! fails its cook, since it has no level to drop to. A capped texture splits into its tail and levels
//! from its new top.
//!
//! **Every cook has a cap of its own** ([`stored_limit`], M6 Z3): the longest side every GPU of its
//! tier loads, 8192 on desktop and 4096 on mobile. A texture with no `max_size`, or one over that, is
//! capped there as if its sidecar said so, and one with no mips over it fails its cook, so no cook
//! stores a texture a device of its tier refuses to upload. `check`'s `device-size` names both before
//! a cook does. Spec §3.4's budget is 2K a character part on desktop and 1K on mobile, which a
//! content test holds every map a character material binds to ([`cooked_size`] plans the size).
//!
//! # Determinism
//!
//! A cook's output depends only on its inputs, on every machine of an architecture (spec §5.27,
//! "Reproducible cooks"): mips are computed in a fixed order in scalar code, the cooker itself
//! quantizes texels before an encoder sees them (the `encode` module), sRGB decoding uses
//! `sapphire_math::det` rather than the platform's `powf`, a level encodes in strips of block rows
//! on threads with the same bytes as on one (`kernels::strips`), and the KTX2 writer writes no
//! timestamps. The block encoders are SIMD kernels that pick an
//! instruction set at run time, so the `kernels` module calls one fixed set by name: AVX2 on
//! x86-64, NEON on Arm. None of the x86-64 kernels it calls uses a reciprocal estimate, whose low
//! bits differ between Intel's and AMD's CPUs, so BC7 there is Intel's kernel rather than `bc7e`.
//! An x86 cook and an Arm cook still differ in their block bits, because the kernels differ per
//! architecture; the test `cooks_the_same_bytes_on_every_machine_of_an_architecture` pins both.
//!
//! # Later milestones
//!
//! - Texture arrays (the ramp arrays C1 indexes by material ID) and cubemaps (the sky, W2),
//!   as further shapes of the same container.
//! - Mips that preserve alpha-tested coverage, for hair and lashes (ctt's issue #107 is the
//!   same problem in its own mip generator).

pub mod mips;

mod encode;
mod kernels;

pub use self::kernels::EncodeError;

use std::num::NonZeroU32;
use std::path::Path;

use sapphire_assets::AssetId;
use sapphire_assets::character_maps::face_sdf;
use sapphire_assets::texture::{
    AstcBlock, Component, Swizzle, Texture, TextureDesc, TextureFormat, TextureFormatError, TextureTail,
    full_mip_count, tail_top,
};
use sapphire_assets::texture_level::TextureLevel;
use sapphire_serialize::cooked::{AlignedVec, CookedError};
use serde::{Deserialize, Serialize};

use self::encode::{AstcUsage, Encoding};
use self::mips::{Level, MipFilter};
use crate::cache::Stage;
use crate::cook::Cook;
use crate::import::image::{
    self as image_import, ChannelLayout, ImageImportError, SourceFormat, SourceImage, Transfer,
};

/// Mips, encoding and the KTX2 container, as cache keys know them. Bump the version whenever
/// they change output for the same image. The name carries the versions of the crates whose
/// output the cook embeds, and a test keeps it in step with `Cargo.lock`: every `ctt*` crate
/// (the encoders are separate crates on caret ranges, so `cargo update` can move them alone)
/// and `ktx2`, whose generated descriptors the reader compares byte for byte. 4: x86-64 encodes BC7
/// with Intel's kernel (M4 C4). 5: astcenc builds without floating-point contraction on AArch64, as
/// every C++ dependency there does (M4 C6), which moved AArch64's ASTC blocks and nothing on x86-64.
/// 6: a large texture's own asset is its tail, and its levels above are assets of their own (M5 M3).
/// 7: every cook caps what it stores at [`stored_limit`] (M6 Z3), which moved no texture under it.
pub const COOKER: Stage = Stage { name: "ktx2 (ktx2 0.5.0, ctt 0.6.1)", version: 7 };

/// The longest side a texture may store on `cook`: what every GPU of the cook's tier samples. Vulkan's floor,
/// and older phones', is 4096; desktop GPUs take 16384, but past 8192 (wgpu's default) is a sign of a map too
/// large for one part. Every texture's cook caps there ("Size per cook" in the [module docs](self)), and so does
/// a merge's atlas ([`crate::merge`]).
pub fn stored_limit(cook: Cook) -> u32 {
    match cook {
        Cook::Desktop => 8192,
        Cook::Mobile => 4096,
    }
}

/// The largest finite half float, the top of BC6H's and RGBA16F's range.
const HALF_MAX: f32 = 65504.0;

/// Import settings for textures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TextureSettings {
    /// What the texture holds, which decides how it cooks.
    pub class: TextureClass,
    /// The longest side each cook stores ("Size per cook" in the [module docs](self)). Written only
    /// when a cook has one.
    #[serde(skip_serializing_if = "MaxSize::is_none")]
    pub max_size: MaxSize,
}

impl From<TextureClass> for TextureSettings {
    /// A texture of `class`, at its source's size on every cook.
    fn from(class: TextureClass) -> Self {
        Self { class, max_size: MaxSize::NONE }
    }
}

/// The longest side, in texels, a texture's cook stores, per cook: `None` stores the source's size.
/// A cook drops its chain's top levels to meet its cap ("Size per cook" in the [module docs](self)).
///
/// Both cooks are always written once one is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaxSize {
    pub desktop: Option<NonZeroU32>,
    pub mobile: Option<NonZeroU32>,
}

impl MaxSize {
    /// No cap on either cook.
    pub const NONE: Self = Self { desktop: None, mobile: None };

    /// Whether neither cook has a cap.
    pub fn is_none(&self) -> bool {
        *self == Self::NONE
    }

    /// `cook`'s cap, if it has one.
    pub fn of(self, cook: Cook) -> Option<NonZeroU32> {
        match cook {
            Cook::Desktop => self.desktop,
            Cook::Mobile => self.mobile,
        }
    }
}

/// What a texture holds. See the [module docs](self) for how each cooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextureClass {
    /// Albedo and other colors, sRGB-encoded.
    Color(ColorSettings),
    /// Tangent-space normal maps.
    Normal(NormalSettings),
    /// Linear data in one to four channels: AO, specular, matcap and outline masks.
    Mask(MaskSettings),
    /// Shadow-color ramps, one row per material: uncompressed sRGB.
    Ramp(RampSettings),
    /// Packed character control maps (shadow bias, specular, material ID): linear RGBA.
    Ilm(IlmSettings),
    /// SDF face-shadow threshold maps.
    Sdf(SdfSettings),
    /// High dynamic range color: skies, emissive, environment light.
    Hdr(HdrSettings),
}

impl Default for TextureClass {
    fn default() -> Self {
        Self::Color(ColorSettings::default())
    }
}

impl TextureClass {
    /// The name used in messages.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Color(_) => "color",
            Self::Normal(_) => "normal",
            Self::Mask(_) => "mask",
            Self::Ramp(_) => "ramp",
            Self::Ilm(_) => "ILM",
            Self::Sdf(_) => "SDF",
            Self::Hdr(_) => "HDR",
        }
    }

    /// How integer samples encode RGB: colors are sRGB in PNG and TGA files, data is linear.
    pub fn transfer(&self) -> Transfer {
        match self {
            Self::Color(_) | Self::Ramp(_) | Self::Hdr(_) => Transfer::Srgb,
            Self::Normal(_) | Self::Mask(_) | Self::Ilm(_) | Self::Sdf(_) => Transfer::Linear,
        }
    }

    /// The brightest linear RGB its cooked texture holds: what anything reading the source as a shader
    /// will read the texture stops at.
    pub fn peak(&self) -> f32 {
        match self {
            Self::Hdr(_) => HALF_MAX,
            Self::Color(_)
            | Self::Normal(_)
            | Self::Mask(_)
            | Self::Ramp(_)
            | Self::Ilm(_)
            | Self::Sdf(_) => 1.0,
        }
    }

    /// Whether the cook writes a full mip chain or only level 0.
    pub fn mips(&self) -> bool {
        match self {
            Self::Color(s) => s.mips,
            Self::Normal(s) => s.mips,
            Self::Mask(s) => s.mips,
            Self::Ramp(s) => s.mips,
            Self::Ilm(s) => s.mips,
            Self::Sdf(s) => s.mips,
            Self::Hdr(s) => s.mips,
        }
    }

    /// Whether its textures split into a tail and levels ("Tails and levels" in the [module docs](self)):
    /// colors, normals, masks and HDR. Ramps, ILM and SDF maps decide a character's tones, so they stay
    /// whole, as every generated character map does.
    pub fn streams(&self) -> bool {
        match self {
            Self::Color(_) | Self::Normal(_) | Self::Mask(_) | Self::Hdr(_) => true,
            Self::Ramp(_) | Self::Ilm(_) | Self::Sdf(_) => false,
        }
    }
}

/// Settings for [`TextureClass::Color`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ColorSettings {
    pub mips: bool,
    /// The mobile cook's ASTC block.
    pub astc_block: AstcBlock,
}

impl Default for ColorSettings {
    fn default() -> Self {
        Self { mips: true, astc_block: AstcBlock::B4x4 }
    }
}

/// Settings for [`TextureClass::Normal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NormalSettings {
    pub mips: bool,
    /// Negate Y: the source uses DirectX's `-Y` convention rather than glTF's `+Y`.
    pub flip_y: bool,
    /// The mobile cook's ASTC block.
    pub astc_block: AstcBlock,
}

impl Default for NormalSettings {
    fn default() -> Self {
        Self { mips: true, flip_y: false, astc_block: AstcBlock::B4x4 }
    }
}

/// Settings for [`TextureClass::Mask`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaskSettings {
    pub mips: bool,
    /// How many of the source's logical channels to keep, which picks the format.
    pub channels: MaskChannels,
    /// The mobile cook's ASTC block.
    pub astc_block: AstcBlock,
}

impl Default for MaskSettings {
    fn default() -> Self {
        Self { mips: true, channels: MaskChannels::Auto, astc_block: AstcBlock::B4x4 }
    }
}

/// How many channels a mask keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaskChannels {
    /// As many as the source has: gray 1, gray + alpha 2, RGB 3, RGBA 4.
    #[default]
    Auto,
    One,
    Two,
    Three,
    Four,
}

/// Settings for [`TextureClass::Ramp`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RampSettings {
    /// Off by default: mips would blend the rows of different materials.
    pub mips: bool,
}

/// Settings for [`TextureClass::Ilm`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IlmSettings {
    /// A material-ID channel blends across material borders in mips; maps that rely on exact
    /// IDs at a distance can turn mips off.
    pub mips: bool,
}

impl Default for IlmSettings {
    fn default() -> Self {
        Self { mips: true }
    }
}

/// Settings for [`TextureClass::Sdf`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SdfSettings {
    pub mips: bool,
    /// One threshold channel, or horizontal and vertical ones.
    pub channels: SdfChannels,
    /// The desktop cook's precision; the mobile cook is always 8-bit.
    pub precision: SdfPrecision,
}

impl Default for SdfSettings {
    fn default() -> Self {
        Self { mips: true, channels: SdfChannels::One, precision: SdfPrecision::Unorm16 }
    }
}

/// How many threshold channels an SDF map has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SdfChannels {
    #[default]
    One,
    Two,
}

/// Bits per channel of a desktop SDF map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SdfPrecision {
    Unorm8,
    #[default]
    Unorm16,
}

/// Settings for [`TextureClass::Hdr`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HdrSettings {
    pub mips: bool,
    /// The mobile cook's format.
    pub mobile_format: HdrMobileFormat,
}

impl Default for HdrSettings {
    fn default() -> Self {
        Self { mips: true, mobile_format: HdrMobileFormat::Rgb9e5 }
    }
}

/// The uncompressed HDR format of the mobile cook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HdrMobileFormat {
    /// Shared-exponent RGB, 4 bytes per texel, no alpha.
    #[default]
    Rgb9e5,
    /// Half-float RGBA, 8 bytes per texel.
    Rgba16Float,
}

/// Errors from importing or cooking a texture.
#[derive(Debug, thiserror::Error)]
pub enum TextureError {
    #[error("{} is not a texture source (expected .png, .tga or .exr)", path.display())]
    UnsupportedSource { path: std::path::PathBuf },
    #[error("failed to import the image")]
    Import(#[from] ImageImportError),
    #[error("{class} textures with this setting need {needed} channels; the source has {found}")]
    Channels { class: &'static str, needed: usize, found: usize },
    #[error("can't cook as {:?}", .0.format)]
    Shape(TextureDesc, #[source] TextureFormatError),
    #[error("{width} × {height} is over the {cook} cook's max_size of {cap}, with no mips to drop to it")]
    OverCap { cook: Cook, cap: u32, width: u32, height: u32 },
    #[error(
        "{width} × {height} is over {limit} a side, the most every GPU the {cook} cook is for loads, with no mips \
         to drop to it: make it at most {limit} a side, or give it mips"
    )]
    OverLimit { cook: Cook, limit: u32, width: u32, height: u32 },
    #[error("the {cook} cook's cap of {cap} lands on level {level}, which can't be a top")]
    CapLevel {
        cook: Cook,
        cap: u32,
        level: u32,
        #[source]
        source: TextureFormatError,
    },
    #[error("failed to encode mip level {level} as {format:?}")]
    Encode {
        level: u32,
        format: TextureFormat,
        #[source]
        source: EncodeError,
    },
    #[error(
        "the cook planned {planned} levels above the texture's tail from its header, but its chain has {found}"
    )]
    PlannedLevels { planned: u32, found: u32 },
    #[error("can't write a texture level")]
    Cooked(#[source] CookedError),
}

/// How a cook stores a class: chosen from the class, the cook and the source's channels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub format: TextureFormat,
    pub swizzle: Swizzle,
    pub filter: MipFilter,
    encoding: Encoding,
    texel: Texel,
}

/// How a source pixel becomes the value mips are computed on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Texel {
    /// Expanded RGBA as imported.
    Rgba,
    /// The first `n` logical channels, the rest as a GPU samples a format without them
    /// (RGB 0, alpha 1).
    Channels(usize),
    /// A one-channel SDF face map: R, then G 1 as its swizzle reads it
    /// (`character_maps::face_sdf::ONE_CHANNEL_SWIZZLE`), so nothing shadows by the vertical
    /// channel.
    SdfHorizontal,
    /// X and Y in `[0, 1]` → a unit vector, Z rebuilt.
    Normal { flip_y: bool },
    /// RGB clamped to what half floats hold; alpha kept unless the format has none.
    Hdr { alpha: bool },
}

const R001: Swizzle = Swizzle([Component::R, Component::Zero, Component::Zero, Component::One]);
const RA01: Swizzle = Swizzle([Component::R, Component::A, Component::Zero, Component::One]);

/// The format and handling `class` gets in `cook`, for a source with `layout`.
pub fn plan(class: &TextureClass, cook: Cook, layout: ChannelLayout) -> Result<Plan, TextureError> {
    let available = layout.channel_count();
    let need = |needed: usize| {
        if needed <= available {
            Ok(needed)
        } else {
            Err(TextureError::Channels { class: class.name(), needed, found: available })
        }
    };
    let astc = |block, srgb| TextureFormat::Astc { block, srgb };
    let make = |format, encoding, swizzle, filter, texel| Plan { format, swizzle, filter, encoding, texel };
    let identity = Swizzle::IDENTITY;
    Ok(match (*class, cook) {
        (TextureClass::Color(_), Cook::Desktop) => make(
            TextureFormat::Bc7RgbaUnormSrgb,
            Encoding::Bc7 { perceptual: true },
            identity,
            MipFilter::Color,
            Texel::Rgba,
        ),
        (TextureClass::Color(s), Cook::Mobile) => make(
            astc(s.astc_block, true),
            Encoding::Astc(AstcUsage::Color),
            identity,
            MipFilter::Color,
            Texel::Rgba,
        ),
        (TextureClass::Normal(s), _) => {
            need(2)?;
            let texel = Texel::Normal { flip_y: s.flip_y };
            match cook {
                Cook::Desktop => {
                    make(TextureFormat::Bc5RgUnorm, Encoding::Ispc, identity, MipFilter::Normal, texel)
                }
                Cook::Mobile => make(
                    astc(s.astc_block, false),
                    Encoding::Astc(AstcUsage::Normal),
                    RA01,
                    MipFilter::Normal,
                    texel,
                ),
            }
        }
        (TextureClass::Mask(s), _) => {
            let channels = need(match s.channels {
                MaskChannels::Auto => available,
                MaskChannels::One => 1,
                MaskChannels::Two => 2,
                MaskChannels::Three => 3,
                MaskChannels::Four => 4,
            })?;
            let texel = Texel::Channels(channels);
            let block = astc(s.astc_block, false);
            let (format, encoding, swizzle) = match (cook, channels) {
                (Cook::Desktop, 1) => (TextureFormat::Bc4RUnorm, Encoding::Ispc, identity),
                (Cook::Desktop, 2) => (TextureFormat::Bc5RgUnorm, Encoding::Ispc, identity),
                (Cook::Desktop, _) => {
                    (TextureFormat::Bc7RgbaUnorm, Encoding::Bc7 { perceptual: false }, identity)
                }
                (Cook::Mobile, 1) => (block, Encoding::Astc(AstcUsage::OneChannel), R001),
                (Cook::Mobile, 2) => (block, Encoding::Astc(AstcUsage::TwoChannels), RA01),
                (Cook::Mobile, _) => (block, Encoding::Astc(AstcUsage::Data), identity),
            };
            make(format, encoding, swizzle, MipFilter::Data, texel)
        }
        (TextureClass::Ramp(_), _) => make(
            TextureFormat::Rgba8UnormSrgb,
            Encoding::Uncompressed,
            identity,
            MipFilter::Data,
            Texel::Rgba,
        ),
        (TextureClass::Ilm(_), Cook::Desktop) => make(
            TextureFormat::Bc7RgbaUnorm,
            Encoding::Bc7 { perceptual: false },
            identity,
            MipFilter::Data,
            Texel::Rgba,
        ),
        (TextureClass::Ilm(_), Cook::Mobile) => make(
            astc(AstcBlock::B4x4, false),
            Encoding::Astc(AstcUsage::Data),
            identity,
            MipFilter::Data,
            Texel::Rgba,
        ),
        (TextureClass::Sdf(s), _) => {
            let channels = need(match s.channels {
                SdfChannels::One => 1,
                SdfChannels::Two => 2,
            })?;
            let wide = cook == Cook::Desktop && s.precision == SdfPrecision::Unorm16;
            let format = match (channels, wide) {
                (1, false) => TextureFormat::R8Unorm,
                (1, true) => TextureFormat::R16Unorm,
                (_, false) => TextureFormat::Rg8Unorm,
                (_, true) => TextureFormat::Rg16Unorm,
            };
            let (swizzle, texel) = match channels {
                1 => (face_sdf::ONE_CHANNEL_SWIZZLE, Texel::SdfHorizontal),
                _ => (identity, Texel::Channels(channels)),
            };
            make(format, Encoding::Uncompressed, swizzle, MipFilter::Data, texel)
        }
        (TextureClass::Hdr(_), Cook::Desktop) => make(
            TextureFormat::Bc6hRgbUfloat,
            Encoding::Ispc,
            identity,
            MipFilter::Data,
            Texel::Hdr { alpha: false },
        ),
        (TextureClass::Hdr(s), Cook::Mobile) => {
            let (format, alpha) = match s.mobile_format {
                HdrMobileFormat::Rgb9e5 => (TextureFormat::Rgb9e5Ufloat, false),
                HdrMobileFormat::Rgba16Float => (TextureFormat::Rgba16Float, true),
            };
            make(format, Encoding::Uncompressed, identity, MipFilter::Data, Texel::Hdr { alpha })
        }
    })
}

/// A texture before encoding: its shape and every level's texels, linear, in the texture's
/// logical channels. Sampling the cooked texture and applying its swizzle gives these values,
/// up to the encoder's error.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedTexture {
    pub desc: TextureDesc,
    pub levels: Vec<Level>,
    encoding: Encoding,
}

/// A cooked texture: its shape and every level's bytes in the cooked format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookedTexture {
    pub desc: TextureDesc,
    pub levels: Vec<Vec<u8>>,
}

impl CookedTexture {
    /// The texture, borrowing these levels.
    pub fn texture(&self) -> Texture<'_> {
        Texture { desc: self.desc, levels: self.levels.iter().map(Vec::as_slice).collect() }
    }

    /// The texture as a cooked KTX2 file.
    pub fn to_ktx2(&self) -> Vec<u8> {
        self.texture().to_ktx2().expect("cooked textures are validated before encoding")
    }

    /// How many of its levels a cook of `settings` stores above its tail ([`tail_top`]).
    pub fn levels_above(&self, settings: &TextureSettings) -> u32 {
        if settings.class.streams() { tail_top(&self.desc) } else { 0 }
    }

    /// Its tail, below its first `above` levels: the texture's own asset, a KTX2 file.
    pub fn tail(&self, above: u32) -> Vec<u8> {
        let desc = below(&self.desc, above);
        let levels = self.levels[above as usize..].iter().map(Vec::as_slice).collect();
        TextureTail { texture: Texture { desc, levels }, above }
            .to_ktx2()
            .expect("a split at the tail's top makes a valid tail")
    }

    /// Its level `level`, above its tail, as the asset of its own it cooks to: a level of `texture`.
    pub fn level(&self, texture: AssetId, level: u32) -> Result<AlignedVec, CookedError> {
        let (width, height) = self.desc.level_extent(level);
        let format = self.desc.format.vk_format();
        let data = self.levels[level as usize].clone();
        TextureLevel { texture, level, format, width, height, data }.to_cooked()
    }
}

// Generated images bypass the file decoder's finite-value check.
fn check_hdr(image: &SourceImage, settings: &TextureSettings) -> Result<(), TextureError> {
    if matches!(settings.class, TextureClass::Hdr(_))
        && let Some(i) = image.pixels.iter().position(|p| p.iter().any(|v| !v.is_finite()))
    {
        let width = image.width.max(1) as usize;
        return Err(ImageImportError::NonFinite { x: (i % width) as u32, y: (i / width) as u32 }.into());
    }
    Ok(())
}

/// Plans `image` for `cook` and builds its mip chain.
pub fn prepare(
    image: &SourceImage,
    settings: &TextureSettings,
    cook: Cook,
) -> Result<PreparedTexture, TextureError> {
    check_hdr(image, settings)?;
    prepare_pixels(
        image.width,
        image.height,
        image.layout,
        settings,
        cook,
        |texel| image.pixels.iter().map(|&pixel| prepare_texel(texel, image.layout, pixel)).collect(),
        mips::chain_from,
    )
}

/// The source cook already owns the decoded storage; transform it in place before mip filtering.
fn prepare_owned(
    mut image: SourceImage,
    settings: &TextureSettings,
    cook: Cook,
) -> Result<PreparedTexture, TextureError> {
    check_hdr(&image, settings)?;
    prepare_pixels(
        image.width,
        image.height,
        image.layout,
        settings,
        cook,
        |texel| {
            for pixel in &mut image.pixels {
                *pixel = prepare_texel(texel, image.layout, *pixel);
            }
            image.pixels
        },
        mips::chain_from,
    )
}

fn prepare_pixels(
    width: u32,
    height: u32,
    layout: ChannelLayout,
    settings: &TextureSettings,
    cook: Cook,
    pixels: impl FnOnce(Texel) -> Vec<[f32; 4]>,
    chain: impl FnOnce(Level, MipFilter, u32, u32) -> Vec<Level>,
) -> Result<PreparedTexture, TextureError> {
    let plan = plan(&settings.class, cook, layout)?;
    // Before any work: a size the format can't hold, or a cap the chain can't meet, fails here, not
    // after encoding.
    let (desc, dropped) = shape(&plan, settings, cook, width, height)?;
    let level0 = Level { width, height, pixels: pixels(plan.texel) };
    // The source's whole chain, less the levels over the cap: the levels an uncapped cook keeps there.
    let mut levels = chain(level0, plan.filter, dropped, desc.mip_level_count + dropped);
    if let Texel::Normal { .. } = plan.texel {
        // Back from unit vectors to the stored X and Y.
        for level in &mut levels {
            for pixel in &mut level.pixels {
                *pixel = [pixel[0] * 0.5 + 0.5, pixel[1] * 0.5 + 0.5, 0.0, 1.0];
            }
        }
    }
    Ok(PreparedTexture { desc, levels, encoding: plan.encoding })
}

impl PreparedTexture {
    /// Encodes every level, each a block format's in strips on as many threads as the machine has.
    pub fn encode(&self) -> Result<CookedTexture, TextureError> {
        self.encode_with(encode::encode_level)
    }

    /// Encodes every level on up to `threads` threads: the same bytes as [`Self::encode`]'s. For a cook that
    /// spreads its own work over threads, as an effect sheet's frames are (M6 N4a).
    pub fn encode_on(&self, threads: usize) -> Result<CookedTexture, TextureError> {
        self.encode_with(|texels, format, encoding| {
            encode::encode_level_on(texels, format, encoding, threads)
        })
    }

    fn encode_with(
        &self,
        encode: impl Fn(&Level, TextureFormat, Encoding) -> Result<Vec<u8>, EncodeError>,
    ) -> Result<CookedTexture, TextureError> {
        let format = self.desc.format;
        let levels = (0..)
            .zip(&self.levels)
            .map(|(level, texels)| {
                encode(texels, format, self.encoding).map_err(|source| TextureError::Encode {
                    level,
                    format,
                    source,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(CookedTexture { desc: self.desc, levels })
    }
}

/// Cooks `image` for `cook`.
pub fn cook(
    image: &SourceImage,
    settings: &TextureSettings,
    cook: Cook,
) -> Result<CookedTexture, TextureError> {
    prepare(image, settings, cook)?.encode()
}

/// Cooks `image` for `cook` with levels of its own: `chain(level0, filter, count)` makes the whole chain, level 0
/// first, as [`mips::chain`] would (M6 W16d: an impostor atlas's views filtered each alone).
pub fn cook_with_chain(
    image: &SourceImage,
    settings: &TextureSettings,
    cook: Cook,
    chain: impl FnOnce(Level, MipFilter, u32) -> Vec<Level>,
) -> Result<CookedTexture, TextureError> {
    check_hdr(image, settings)?;
    let pixels =
        |texel| image.pixels.iter().map(|&pixel| prepare_texel(texel, image.layout, pixel)).collect();
    // Custom builders may need earlier levels to generate later ones. Preserve their contract.
    let retained = |level, filter, first: u32, count| {
        let mut levels = chain(level, filter, count);
        levels.drain(..first as usize);
        levels
    };
    prepare_pixels(image.width, image.height, image.layout, settings, cook, pixels, retained)?.encode()
}

/// Imports a texture source read from `path`, as its class reads it.
pub fn import(path: &Path, bytes: &[u8], settings: &TextureSettings) -> Result<SourceImage, TextureError> {
    let format = SourceFormat::from_path(path)
        .ok_or_else(|| TextureError::UnsupportedSource { path: path.to_owned() })?;
    Ok(image_import::import_slice(bytes, format, settings.class.transfer())?)
}

/// Conservative scheduling estimate from the borrowed color cook's measured 411 MiB peak at
/// 2048 × 2048: source and level 0 at 16 bytes each, widened level 0 at 28, largest intermediate at
/// 14 and result at 7, chain so far at about 5, plus encoder input. The source cook now transfers
/// level 0's storage; keep the estimate conservative until complete-cook peaks justify a lower one.
pub(crate) const COOK_BYTES_PER_TEXEL: u64 = 100;

/// About what cooking the texture source in `bytes` holds at its peak, from its header: nothing if that
/// doesn't read, since neither will the rest of it.
pub fn cook_memory(path: &Path, bytes: &[u8]) -> u64 {
    let size = SourceFormat::from_path(path).and_then(|format| image_import::header_size(bytes, format));
    // A header says what it likes, and a size over the budget is the import's to refuse.
    size.map_or(0, |(width, height)| {
        (u64::from(width) * u64::from(height)).saturating_mul(COOK_BYTES_PER_TEXEL)
    })
}

/// Imports and cooks one texture source: the bytes of its cooked KTX2 file, whole.
pub fn cook_source(
    path: &Path,
    bytes: &[u8],
    settings: &TextureSettings,
    cook: Cook,
) -> Result<Vec<u8>, TextureError> {
    Ok(cook_chain(path, bytes, settings, cook)?.to_ktx2())
}

/// Imports and cooks one texture source: its whole mip chain, which [`CookedTexture::tail`] and
/// [`CookedTexture::level`] split as the cook stores it.
pub fn cook_chain(
    path: &Path,
    bytes: &[u8],
    settings: &TextureSettings,
    cook: Cook,
) -> Result<CookedTexture, TextureError> {
    let image = import(path, bytes, settings)?;
    let cooked = prepare_owned(image, settings, cook)?.encode()?;
    // The plan split the texture by its source's header, before anything cooked.
    let (planned, found) = (planned_levels(path, bytes, settings, cook), cooked.levels_above(settings));
    if planned != found {
        return Err(TextureError::PlannedLevels { planned, found });
    }
    Ok(cooked)
}

/// How many levels above its tail a texture of `settings`, cooked for `cook` from a source of
/// `width × height`, splits off ([`tail_top`]): 0 for a texture that stays whole. What the cook plans
/// with, before any texel is read.
pub fn levels_above(settings: &TextureSettings, cook: Cook, width: u32, height: u32) -> u32 {
    if !settings.class.streams() || !settings.class.mips() {
        return 0;
    }
    sized_shape(settings, cook, width, height).map_or(0, |(desc, _)| tail_top(&desc))
}

/// [`levels_above`] for the texture source `bytes` read from `path`, by its header: 0 if that doesn't
/// read, since neither will the rest of it.
pub fn planned_levels(path: &Path, bytes: &[u8], settings: &TextureSettings, cook: Cook) -> u32 {
    let size = SourceFormat::from_path(path).and_then(|format| image_import::header_size(bytes, format));
    size.map_or(0, |(width, height)| levels_above(settings, cook, width, height))
}

/// The size a texture of `settings`, cooked for `cook` from a source of `width × height`, stores: its
/// top level, under the cook's [`MaxSize`]. What the cook plans with, before any texel is read, or why
/// it won't cook.
pub fn cooked_size(
    settings: &TextureSettings,
    cook: Cook,
    width: u32,
    height: u32,
) -> Result<(u32, u32), TextureError> {
    let (desc, _) = sized_shape(settings, cook, width, height)?;
    Ok((desc.width, desc.height))
}

/// [`shape`] from the size alone. A class's block doesn't depend on the source's channels (only
/// whether there are enough), so the plan for four stands for every source.
fn sized_shape(
    settings: &TextureSettings,
    cook: Cook,
    width: u32,
    height: u32,
) -> Result<(TextureDesc, u32), TextureError> {
    shape(&plan(&settings.class, cook, ChannelLayout::Rgba)?, settings, cook, width, height)
}

/// The shape a cook of `settings` in `plan` stores for a source of `width × height`, and how many top
/// levels of the source's chain it drops to meet the cook's [`MaxSize`], or its [`stored_limit`] where that is
/// less: the first level whose longer side is within the cap, which must be able to be the texture's top.
fn shape(
    plan: &Plan,
    settings: &TextureSettings,
    cook: Cook,
    width: u32,
    height: u32,
) -> Result<(TextureDesc, u32), TextureError> {
    let mip_level_count = if settings.class.mips() { full_mip_count(width, height) } else { 1 };
    let desc = TextureDesc { format: plan.format, width, height, mip_level_count, swizzle: plan.swizzle };
    desc.validate().map_err(|error| TextureError::Shape(desc, error))?;
    let limit = stored_limit(cook);
    let asked = settings.max_size.of(cook).map(NonZeroU32::get);
    if asked.is_none() && width.max(height) <= limit {
        return Ok((desc, 0));
    }
    let cap = asked.map_or(limit, |asked| asked.min(limit));
    let within = |level| {
        let (width, height) = desc.level_extent(level);
        width.max(height) <= cap
    };
    // A chain with mips ends at 1 × 1, within any cap; one without has only its source's size.
    let over = match asked {
        Some(asked) if asked <= limit => TextureError::OverCap { cook, cap, width, height },
        _ => TextureError::OverLimit { cook, limit, width, height },
    };
    let dropped = (0..mip_level_count).find(|&level| within(level)).ok_or(over)?;
    let capped = below(&desc, dropped);
    capped.validate().map_err(|source| TextureError::CapLevel { cook, cap, level: dropped, source })?;
    Ok((capped, dropped))
}

/// The shape of `desc`'s levels from `level` down, that level its top.
fn below(desc: &TextureDesc, level: u32) -> TextureDesc {
    let (width, height) = desc.level_extent(level);
    TextureDesc { width, height, mip_level_count: desc.mip_level_count - level, ..*desc }
}

fn prepare_texel(texel: Texel, layout: ChannelLayout, pixel: [f32; 4]) -> [f32; 4] {
    match texel {
        Texel::Rgba => pixel,
        Texel::Channels(n) => {
            let logical = layout.logical(pixel);
            [0, 1, 2, 3].map(|c| {
                if c < n {
                    logical[c]
                } else if c == 3 {
                    1.0
                } else {
                    0.0
                }
            })
        }
        Texel::SdfHorizontal => {
            let [r, ..] = layout.logical(pixel);
            face_sdf::ONE_CHANNEL_SWIZZLE.apply([r, 0.0, 0.0, 1.0])
        }
        Texel::Normal { flip_y } => {
            let [x, y, ..] = layout.logical(pixel);
            let (x, y) = (x * 2.0 - 1.0, y * 2.0 - 1.0);
            let y = if flip_y { -y } else { y };
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            let [x, y, z] = mips::normalize([x, y, z]);
            [x, y, z, 0.0]
        }
        Texel::Hdr { alpha } => {
            let [r, g, b, a] = pixel.map(|v| v.clamp(0.0, HALF_MAX));
            [r, g, b, if alpha { a.min(1.0) } else { 1.0 }]
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use super::*;
    use crate::color::srgb_to_linear;
    use crate::cook::{CookError, CookOptions, CookReport, CookStatus, cook_dir};
    use crate::meta::{self, AssetMeta, ImportSettings, sidecar_path};
    use crate::test_util::TempDir;

    fn image(
        width: u32,
        height: u32,
        layout: ChannelLayout,
        pixel: impl Fn(u32, u32) -> [f32; 4],
    ) -> SourceImage {
        let pixels =
            (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| pixel(x, y)).collect();
        SourceImage::new(width, height, layout, pixels).unwrap()
    }

    /// A smooth pattern with every channel varying.
    fn gradient(width: u32, height: u32) -> SourceImage {
        image(width, height, ChannelLayout::Rgba, |x, y| {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            [srgb_to_linear(u), srgb_to_linear(v), srgb_to_linear(0.5 + 0.4 * (u * 6.0).sin()), 1.0 - 0.5 * v]
        })
    }

    fn settings(class: TextureClass) -> TextureSettings {
        TextureSettings::from(class)
    }

    /// `class` capped at `cap` on `cook` alone.
    fn capped(class: TextureClass, cook: Cook, cap: u32) -> TextureSettings {
        let cap = NonZeroU32::new(cap);
        let max_size = match cook {
            Cook::Desktop => MaxSize { desktop: cap, ..MaxSize::NONE },
            Cook::Mobile => MaxSize { mobile: cap, ..MaxSize::NONE },
        };
        TextureSettings { class, max_size }
    }

    fn format(class: TextureClass, cook: Cook, layout: ChannelLayout) -> (TextureFormat, Swizzle) {
        let plan = plan(&class, cook, layout).unwrap();
        (plan.format, plan.swizzle)
    }

    #[test]
    fn each_class_picks_its_format_per_cook() {
        use ChannelLayout::*;
        use Cook::*;
        use TextureFormat as F;
        let id = Swizzle::IDENTITY;
        let astc = |block, srgb| F::Astc { block, srgb };
        let color = TextureClass::Color(ColorSettings::default());
        assert_eq!(format(color, Desktop, Rgba), (F::Bc7RgbaUnormSrgb, id));
        assert_eq!(format(color, Mobile, Rgb), (astc(AstcBlock::B4x4, true), id));
        let coarse =
            TextureClass::Color(ColorSettings { astc_block: AstcBlock::B8x8, ..ColorSettings::default() });
        assert_eq!(format(coarse, Mobile, Rgba), (astc(AstcBlock::B8x8, true), id));

        let normal = TextureClass::Normal(NormalSettings::default());
        assert_eq!(format(normal, Desktop, Rgb), (F::Bc5RgUnorm, id));
        assert_eq!(format(normal, Mobile, Rgb), (astc(AstcBlock::B4x4, false), RA01));

        let mask = |channels| TextureClass::Mask(MaskSettings { channels, ..MaskSettings::default() });
        assert_eq!(format(mask(MaskChannels::Auto), Desktop, Gray), (F::Bc4RUnorm, id));
        assert_eq!(format(mask(MaskChannels::Auto), Desktop, GrayAlpha), (F::Bc5RgUnorm, id));
        assert_eq!(format(mask(MaskChannels::Auto), Desktop, Rgb), (F::Bc7RgbaUnorm, id));
        assert_eq!(format(mask(MaskChannels::Two), Desktop, Rgba), (F::Bc5RgUnorm, id));
        assert_eq!(format(mask(MaskChannels::One), Mobile, Rgb), (astc(AstcBlock::B4x4, false), R001));
        assert_eq!(format(mask(MaskChannels::Two), Mobile, Rgb), (astc(AstcBlock::B4x4, false), RA01));
        assert_eq!(format(mask(MaskChannels::Auto), Mobile, Rgba), (astc(AstcBlock::B4x4, false), id));

        let ramp = TextureClass::Ramp(RampSettings::default());
        assert_eq!(format(ramp, Desktop, Rgba), (F::Rgba8UnormSrgb, id));
        assert_eq!(format(ramp, Mobile, Rgb), (F::Rgba8UnormSrgb, id));

        let ilm = TextureClass::Ilm(IlmSettings::default());
        assert_eq!(format(ilm, Desktop, Rgba), (F::Bc7RgbaUnorm, id));
        assert_eq!(format(ilm, Mobile, Rgba), (astc(AstcBlock::B4x4, false), id));

        let sdf = |channels, precision| TextureClass::Sdf(SdfSettings { channels, precision, mips: true });
        let r101 = face_sdf::ONE_CHANNEL_SWIZZLE;
        assert_eq!(format(sdf(SdfChannels::One, SdfPrecision::Unorm16), Desktop, Gray), (F::R16Unorm, r101));
        assert_eq!(format(sdf(SdfChannels::One, SdfPrecision::Unorm8), Desktop, Gray), (F::R8Unorm, r101));
        assert_eq!(format(sdf(SdfChannels::Two, SdfPrecision::Unorm16), Desktop, Rgb), (F::Rg16Unorm, id));
        assert_eq!(format(sdf(SdfChannels::One, SdfPrecision::Unorm16), Mobile, Gray), (F::R8Unorm, r101));
        assert_eq!(
            format(sdf(SdfChannels::Two, SdfPrecision::Unorm16), Mobile, GrayAlpha),
            (F::Rg8Unorm, id)
        );

        let hdr = |mobile_format| TextureClass::Hdr(HdrSettings { mobile_format, mips: true });
        assert_eq!(format(hdr(HdrMobileFormat::Rgb9e5), Desktop, Rgb), (F::Bc6hRgbUfloat, id));
        assert_eq!(format(hdr(HdrMobileFormat::Rgb9e5), Mobile, Rgb), (F::Rgb9e5Ufloat, id));
        assert_eq!(format(hdr(HdrMobileFormat::Rgba16Float), Mobile, Rgba), (F::Rgba16Float, id));

        // Classes that need more channels than the source has say so.
        assert!(matches!(
            plan(&normal, Desktop, Gray),
            Err(TextureError::Channels { class: "normal", needed: 2, found: 1 })
        ));
        assert!(matches!(
            plan(&mask(MaskChannels::Three), Mobile, GrayAlpha),
            Err(TextureError::Channels { needed: 3, found: 2, .. })
        ));
        assert!(matches!(
            plan(&sdf(SdfChannels::Two, SdfPrecision::Unorm8), Desktop, Gray),
            Err(TextureError::Channels { class: "SDF", .. })
        ));
    }

    #[test]
    fn classes_read_sources_and_mip_as_described() {
        use TextureClass as C;
        let defaults = [
            C::Color(ColorSettings::default()),
            C::Normal(NormalSettings::default()),
            C::Mask(MaskSettings::default()),
            C::Ramp(RampSettings::default()),
            C::Ilm(IlmSettings::default()),
            C::Sdf(SdfSettings::default()),
            C::Hdr(HdrSettings::default()),
        ];
        let srgb: Vec<bool> = defaults.iter().map(|class| class.transfer() == Transfer::Srgb).collect();
        assert_eq!(srgb, [true, false, false, true, false, false, true]);
        let mips: Vec<bool> = defaults.iter().map(TextureClass::mips).collect();
        assert_eq!(mips, [true, true, true, false, true, true, true], "ramps have no mips unless asked");
        assert!(C::Ramp(RampSettings { mips: true }).mips());
    }

    #[test]
    fn prepared_levels_hold_logical_channels() {
        // A gray + alpha mask keeps (l, a) in R and G, with B 0 and A 1 as BC5 samples.
        let mask = image(8, 8, ChannelLayout::GrayAlpha, |_, _| [0.25, 0.25, 0.25, 0.75]);
        let prepared =
            prepare(&mask, &settings(TextureClass::Mask(MaskSettings::default())), Cook::Desktop).unwrap();
        assert_eq!(prepared.desc.mip_level_count, 4);
        assert!(
            prepared.levels.iter().all(|level| level.pixels.iter().all(|&p| p == [0.25, 0.75, 0.0, 1.0]))
        );

        // Normals: X and Y back in [0, 1] at every level, unit length with Z rebuilt.
        let tilted = image(4, 4, ChannelLayout::Rgb, |x, _| {
            if x % 2 == 0 { [0.8, 0.5, 1.0, 1.0] } else { [0.2, 0.5, 1.0, 1.0] }
        });
        let class = TextureClass::Normal(NormalSettings::default());
        let prepared = prepare(&tilted, &settings(class), Cook::Mobile).unwrap();
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(
            close(prepared.levels[0].pixels[0], [0.8, 0.5, 0.0, 1.0]),
            "{:?}",
            prepared.levels[0].pixels[0]
        );
        // Opposite tilts average to straight up.
        assert!(
            prepared.levels[1].pixels.iter().all(|p| (p[0] - 0.5).abs() < 1e-6 && (p[1] - 0.5).abs() < 1e-6)
        );
        let flipped = TextureClass::Normal(NormalSettings { flip_y: true, ..NormalSettings::default() });
        let up = image(4, 4, ChannelLayout::Rgb, |_, _| [0.5, 0.9, 1.0, 1.0]);
        let prepared = prepare(&up, &settings(flipped), Cook::Desktop).unwrap();
        assert!((prepared.levels[0].pixels[0][1] - 0.1).abs() < 1e-6);
        // X² + Y² > 1 (a badly quantized texel) renormalizes onto the unit circle.
        let over = image(4, 4, ChannelLayout::Rgb, |_, _| [1.0, 1.0, 0.5, 1.0]);
        let p = prepare(&over, &settings(class), Cook::Desktop).unwrap().levels[0].pixels[0];
        let (x, y) = (p[0] * 2.0 - 1.0, p[1] * 2.0 - 1.0);
        assert!(((x * x + y * y).sqrt() - 1.0).abs() < 1e-6);

        let mut bad = gradient(4, 4);
        bad.pixels[6][0] = f32::NAN;
        let hdr_settings = settings(TextureClass::Hdr(HdrSettings::default()));
        assert!(matches!(
            prepare(&bad, &hdr_settings, Cook::Mobile),
            Err(TextureError::Import(ImageImportError::NonFinite { x: 2, y: 1 }))
        ));

        // HDR clamps to what half floats hold, and drops alpha where the format has none.
        let hdr = image(4, 4, ChannelLayout::Rgba, |_, _| [-1.0, 70000.0, 2.5, 0.5]);
        let class = TextureClass::Hdr(HdrSettings::default());
        assert_eq!(
            prepare(&hdr, &settings(class), Cook::Mobile).unwrap().levels[0].pixels[0],
            [0.0, HALF_MAX, 2.5, 1.0]
        );
        let rgba =
            TextureClass::Hdr(HdrSettings { mobile_format: HdrMobileFormat::Rgba16Float, mips: false });
        let prepared = prepare(&hdr, &settings(rgba), Cook::Mobile).unwrap();
        assert_eq!((prepared.desc.mip_level_count, prepared.levels[0].pixels[0][3]), (1, 0.5));
    }

    #[test]
    fn block_formats_need_whole_blocks() {
        let odd = gradient(30, 32);
        let color = settings(TextureClass::Color(ColorSettings::default()));
        let error = prepare(&odd, &color, Cook::Desktop).unwrap_err();
        assert!(
            matches!(
                error,
                TextureError::Shape(_, TextureFormatError::NotWholeBlocks { width: 30, height: 32, .. })
            ),
            "{error:?}"
        );
        // Uncompressed classes take any size, down to 1×1 levels.
        let ramp = settings(TextureClass::Ramp(RampSettings { mips: true }));
        let cooked = cook(&gradient(7, 3), &ramp, Cook::Mobile).unwrap();
        assert_eq!(cooked.desc.mip_level_count, 3);
        assert_eq!(cooked.levels.iter().map(Vec::len).collect::<Vec<_>>(), [7 * 3 * 4, 3 * 4, 4]);
        // A 6×6 ASTC block needs sizes in multiples of 6.
        let six = settings(TextureClass::Color(ColorSettings { astc_block: AstcBlock::B6x6, mips: true }));
        assert!(prepare(&gradient(32, 32), &six, Cook::Mobile).is_err());
        assert!(prepare(&gradient(36, 24), &six, Cook::Mobile).is_ok());
    }

    #[test]
    fn every_class_cooks_to_a_valid_ktx2_on_both_cooks() {
        use TextureClass as C;
        let classes = [
            C::Color(ColorSettings::default()),
            C::Normal(NormalSettings::default()),
            C::Mask(MaskSettings::default()),
            C::Mask(MaskSettings { channels: MaskChannels::One, ..MaskSettings::default() }),
            C::Mask(MaskSettings { channels: MaskChannels::Two, ..MaskSettings::default() }),
            C::Ramp(RampSettings::default()),
            C::Ilm(IlmSettings::default()),
            C::Sdf(SdfSettings::default()),
            C::Sdf(SdfSettings { channels: SdfChannels::Two, ..SdfSettings::default() }),
            C::Hdr(HdrSettings::default()),
            C::Hdr(HdrSettings { mobile_format: HdrMobileFormat::Rgba16Float, mips: true }),
        ];
        let source = gradient(24, 16);
        for class in classes {
            for cook in Cook::ALL {
                let cooked = self::cook(&source, &settings(class), cook).unwrap();
                let bytes = cooked.to_ktx2();
                let texture = Texture::from_ktx2(&bytes).unwrap();
                assert_eq!(texture, cooked.texture(), "{class:?} {cook}: the KTX2 round-trips");
                assert_eq!(texture.desc.mip_level_count, if class.mips() { 5 } else { 1 });
                // Deterministic: a second cook writes the same bytes.
                assert_eq!(
                    self::cook(&source, &settings(class), cook).unwrap().to_ktx2(),
                    bytes,
                    "{class:?} {cook}"
                );
            }
        }
    }

    #[test]
    fn uncompressed_levels_store_their_prepared_values() {
        // RGBA8 sRGB of an 8-bit sRGB source is the source's bytes, exactly.
        let bytes: Vec<[u8; 4]> = (0..12).map(|i| [i * 20, 255 - i * 20, i * 7, 255 - i]).collect();
        let source = image(4, 3, ChannelLayout::Rgba, |x, y| {
            let [r, g, b, a] = bytes[(y * 4 + x) as usize];
            let c = |v: u8| srgb_to_linear(f32::from(v) / 255.0);
            [c(r), c(g), c(b), f32::from(a) / 255.0]
        });
        let cooked =
            cook(&source, &settings(TextureClass::Ramp(RampSettings::default())), Cook::Desktop).unwrap();
        assert_eq!(cooked.levels[0], bytes.concat());

        // 16-bit SDF levels hold the values to 16 bits.
        let sdf = image(4, 4, ChannelLayout::Gray, |x, y| [(x * 4 + y) as f32 / 15.0, 0.0, 0.0, 1.0]);
        let cooked = cook(&sdf, &settings(TextureClass::Sdf(SdfSettings::default())), Cook::Desktop).unwrap();
        let level0: Vec<u16> =
            cooked.levels[0].as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        assert_eq!(level0[1], (4.0 / 15.0 * 65535.0f32).round() as u16);
        assert_eq!(level0[15], 65535);
    }

    #[test]
    fn the_cooker_names_the_locked_encoder_and_container_versions() {
        // (name, version) of every locked package.
        let packages: Vec<(&str, &str)> = include_str!("../../../Cargo.lock")
            .split("[[package]]")
            .filter_map(|package| {
                let field = |key: &str| {
                    let start = package.find(&format!("\n{key} = \""))? + key.len() + 5;
                    package[start..].split('"').next()
                };
                Some((field("name")?, field("version")?))
            })
            .collect();
        let versions = |matches: fn(&str) -> bool| -> Vec<&str> {
            packages.iter().filter(|(name, _)| matches(name)).map(|&(_, version)| version).collect()
        };
        let (ctt, ktx2) = (versions(|name| name.starts_with("ctt")), versions(|name| name == "ktx2"));
        assert!(ctt.len() >= 4 && ktx2.len() == 1, "ctt {ctt:?}, ktx2 {ktx2:?}");
        assert!(ctt.iter().all(|&version| version == ctt[0]), "ctt crates at different versions: {ctt:?}");
        assert_eq!(
            COOKER.name,
            format!("ktx2 (ktx2 {}, ctt {})", ktx2[0], ctt[0]),
            "an encoder or ktx2 upgrade changes cooked bytes: rename the cooker with it"
        );
    }

    /// Committed sources' cooked bytes, pinned per architecture (spec §5.27, "Reproducible cooks"):
    /// on every OS and every CPU of one, a texture cooks the same as on CI's Linux runners, the one
    /// way to catch an encoder whose output depends on the CPU, as BC7's did twice: by the widest
    /// instruction set (C3), then by the CPU's maker through `bc7e`'s reciprocal estimates (C4).
    /// CI's x86-64 runners are AMD's and Intel's, so x86-64's hashes hold across makers. The block
    /// encoders differ between x86-64 and AArch64, so each has its own hashes (a four-channel
    /// mask's ASTC happens to agree). The sources are `gen-combat`'s, whose bytes are themselves
    /// pinned. A failure prints every hash this machine cooked.
    ///
    /// On a deliberate change (an encoder upgrade, a new quantization), the cooker's version
    /// moves too: take the new hashes from this test's failure on each architecture.
    #[test]
    fn cooks_the_same_bytes_on_every_machine_of_an_architecture() {
        // (source, cook, blake3 of the cooked KTX2 on x86-64, the same on AArch64).
        //
        // x86-64's are from M4 C4's BC7 probe (run 43212873352), the same on AMD's and Intel's runners.
        let pinned: [(&str, Cook, &str, &str); 4] = [
            (
                // Mask, four channels: BC7 without perceptual weighting, and ASTC 4×4 data.
                "combat/player/sword_layers.png",
                Cook::Desktop,
                "23966c5990be5c8734a84b4e83e058f2dc4bff2419a32ef4577ffae3148b813f",
                "56842cf141f64a36e96493a873703f94e2317264944bc1fcc1844ca65d3090d1",
            ),
            (
                "combat/player/sword_layers.png",
                Cook::Mobile,
                "9e2e3a5140e79fcce2c6ce26ed4e82db9a91ea915d691abcdc08578bfe532a3c",
                "9e2e3a5140e79fcce2c6ce26ed4e82db9a91ea915d691abcdc08578bfe532a3c",
            ),
            (
                // Color: sRGB decoding, then BC7 sRGB perceptual and ASTC sRGB.
                "combat/lancer/lancer_matcap.png",
                Cook::Desktop,
                "a292bd0f3e693b41c862ce13608f1979d6b930cc38f4cd1553bb54435d6a6b0a",
                "3c3a7bd918af8df5ed73aef492e9e666b1643f74063eef731666e9867b946ba1",
            ),
            (
                "combat/lancer/lancer_matcap.png",
                Cook::Mobile,
                "8a29b99acbbc608ffb90cb9fc746c7d1481edfb055f4356aab11b15c44ec0417",
                "42e60f3ea0e807f67c4152c5342bfdf2d5747f77d65d03ddc58707e43424dabe",
            ),
        ];
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
        let (mut wrong, mut cooked) = (Vec::new(), Vec::new());
        for (source, cook, x86_64, aarch64) in pinned {
            let path = content.join(source);
            let ImportSettings::Texture(settings) = meta::read(&sidecar_path(&path)).unwrap().importer else {
                panic!("{source} isn't a texture");
            };
            let bytes = fs::read(&path).unwrap();
            let hash =
                blake3::hash(&cook_source(&path, &bytes, &settings, cook).unwrap()).to_hex().to_string();
            let expected = if cfg!(target_arch = "x86_64") { x86_64 } else { aarch64 };
            if expected != hash {
                wrong.push(format!("{source} ({cook:?}): {hash}, pinned {expected}"));
            }
            cooked.push(format!("{source} ({cook:?}): {hash}"));
        }
        assert!(
            wrong.is_empty(),
            "cooked bytes moved on {}:\n{}\nall of this machine's cooks:\n{}",
            std::env::consts::ARCH,
            wrong.join("\n"),
            cooked.join("\n")
        );
    }

    /// Writes `image` to `path` in `format`, creating directories.
    fn write_image(path: &Path, image: ::image::DynamicImage, format: ::image::ImageFormat) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        fs::write(path, bytes.into_inner()).unwrap();
    }

    /// A PNG, a TGA and an EXR source under `content/`, cooked through the content cache.
    struct Tree {
        dir: TempDir,
    }

    impl Tree {
        fn new(name: &str) -> Self {
            let tree = Self { dir: TempDir::new(name) };
            let rgba = ::image::RgbaImage::from_fn(32, 16, |x, y| {
                ::image::Rgba([(x * 8) as u8, (y * 16) as u8, 128, 255])
            });
            let png = tree.source().join("characters/albedo.png");
            write_image(&png, rgba.clone().into(), ::image::ImageFormat::Png);
            write_image(&tree.source().join("props/crate.tga"), rgba.into(), ::image::ImageFormat::Tga);
            let sky =
                ::image::Rgb32FImage::from_fn(16, 8, |x, y| ::image::Rgb([x as f32 * 0.5, y as f32, 4.0]));
            write_image(&tree.source().join("sky.exr"), sky.into(), ::image::ImageFormat::OpenExr);
            tree
        }

        fn source(&self) -> std::path::PathBuf {
            self.dir.path().join("content")
        }

        fn out(&self, cook: Cook) -> std::path::PathBuf {
            self.dir.path().join("out").join(cook.name())
        }

        fn cook(&self, cook: Cook, cache: bool) -> CookReport {
            self.try_cook(cook, cache).unwrap()
        }

        fn try_cook(&self, cook: Cook, cache: bool) -> Result<CookReport, CookError> {
            let cache_dir = self.dir.path().join("cache");
            let options = CookOptions {
                cook,
                cache: cache.then_some(cache_dir.as_path()),
                locked: false,
                editor: false,
            };
            cook_dir(&self.source(), &self.out(cook), &options)
        }

        fn set_class(&self, relative: &str, class: TextureClass) {
            self.set(relative, TextureSettings::from(class));
        }

        fn set(&self, relative: &str, settings: TextureSettings) {
            let sidecar = sidecar_path(&self.source().join(relative));
            let mut meta = meta::read(&sidecar).unwrap();
            meta.importer = ImportSettings::Texture(settings);
            fs::write(&sidecar, sapphire_serialize::to_ron::<AssetMeta>(&meta).unwrap()).unwrap();
        }
    }

    fn statuses(report: &CookReport) -> Vec<CookStatus> {
        report.assets.iter().map(|asset| asset.status).collect()
    }

    #[test]
    fn a_textures_cook_says_what_it_holds_from_its_header() {
        let path = Path::new("albedo.png");
        let image = ::image::RgbaImage::new(64, 32);
        let mut bytes = Vec::new();
        image.write_to(&mut Cursor::new(&mut bytes), ::image::ImageFormat::Png).unwrap();
        assert_eq!(cook_memory(path, &bytes), 64 * 32 * COOK_BYTES_PER_TEXEL);
        assert_eq!(cook_memory(path, b"not an image"), 0);
        assert_eq!(cook_memory(Path::new("albedo.unknown"), &bytes), 0);
    }

    #[test]
    fn content_trees_cook_textures_into_ktx2() {
        let tree = Tree::new("texture_tree");
        let srgb_astc = TextureFormat::Astc { block: AstcBlock::B4x4, srgb: true };
        for (cook, formats) in [
            (
                Cook::Desktop,
                [
                    TextureFormat::Bc7RgbaUnormSrgb,
                    TextureFormat::Bc7RgbaUnormSrgb,
                    TextureFormat::Bc6hRgbUfloat,
                ],
            ),
            (Cook::Mobile, [srgb_astc, srgb_astc, TextureFormat::Rgb9e5Ufloat]),
        ] {
            let report = tree.cook(cook, true);
            let outputs: Vec<_> = report.assets.iter().map(|asset| asset.output.clone()).collect();
            let out = tree.out(cook);
            assert_eq!(
                outputs,
                [out.join("characters/albedo.ktx2"), out.join("props/crate.ktx2"), out.join("sky.ktx2")]
            );
            for (output, format) in outputs.iter().zip(formats) {
                let bytes = fs::read(output).unwrap();
                let texture = Texture::from_ktx2(&bytes).unwrap();
                assert_eq!(texture.desc.format, format, "{}", output.display());
            }
        }
        // The first cook made a sidecar per source, with its extension's default class.
        let importer =
            |relative: &str| meta::read(&sidecar_path(&tree.source().join(relative))).unwrap().importer;
        assert_eq!(importer("characters/albedo.png"), ImportSettings::Texture(TextureSettings::default()));
        assert!(matches!(
            importer("sky.exr"),
            ImportSettings::Texture(TextureSettings { class: TextureClass::Hdr(_), .. })
        ));
        // The PNG and the TGA hold the same pixels, so they cook to the same bytes.
        let out = tree.out(Cook::Desktop);
        assert_eq!(
            fs::read(out.join("characters/albedo.ktx2")).unwrap(),
            fs::read(out.join("props/crate.ktx2")).unwrap()
        );
    }

    #[test]
    fn texture_cooks_are_deterministic_and_keyed_by_their_settings() {
        let tree = Tree::new("texture_keys");
        let first = tree.cook(Cook::Desktop, false);
        let bytes: Vec<Vec<u8>> = first.assets.iter().map(|asset| fs::read(&asset.output).unwrap()).collect();
        // Cooking again without a cache produces the same bytes.
        let second = tree.cook(Cook::Desktop, false);
        assert_eq!(statuses(&second), [CookStatus::Cooked; 3]);
        let again: Vec<Vec<u8>> =
            second.assets.iter().map(|asset| fs::read(&asset.output).unwrap()).collect();
        assert_eq!(again, bytes);

        let cached = tree.cook(Cook::Desktop, true);
        assert_eq!(statuses(&tree.cook(Cook::Desktop, true)), [CookStatus::UpToDate; 3]);
        // A new class is a new key: only that texture recooks, to its new format.
        tree.set_class("characters/albedo.png", TextureClass::Mask(MaskSettings::default()));
        let report = tree.cook(Cook::Desktop, true);
        assert_eq!(statuses(&report), [CookStatus::Cooked, CookStatus::UpToDate, CookStatus::UpToDate]);
        assert_ne!(report.assets[0].key, cached.assets[0].key);
        let mask = Texture::from_ktx2(&fs::read(&report.assets[0].output).unwrap()).unwrap().desc;
        assert_eq!(mask.format, TextureFormat::Bc7RgbaUnorm);
        // So is any setting within a class, even one only the other cook uses.
        let coarse =
            TextureClass::Mask(MaskSettings { astc_block: AstcBlock::B8x8, ..MaskSettings::default() });
        tree.set_class("characters/albedo.png", coarse);
        assert_eq!(statuses(&tree.cook(Cook::Desktop, true))[0], CookStatus::Cooked);
        // Going back to the old settings finds the old key's output in the cache.
        tree.set_class("characters/albedo.png", TextureClass::Color(ColorSettings::default()));
        let report = tree.cook(Cook::Desktop, true);
        assert_eq!(
            (report.assets[0].key, report.assets[0].status),
            (cached.assets[0].key, CookStatus::Cached)
        );
        assert_eq!(fs::read(&report.assets[0].output).unwrap(), bytes[0]);
    }

    #[test]
    fn bad_texture_sources_fail_with_their_path() {
        let tree = Tree::new("texture_errors");
        // A normal map needs two channels; a gray source has one.
        let path = tree.source().join("gray.png");
        write_image(&path, ::image::GrayImage::new(8, 8).into(), ::image::ImageFormat::Png);
        tree.cook(Cook::Desktop, false);
        tree.set_class("gray.png", TextureClass::Normal(NormalSettings::default()));
        let texture_error = |error: CookError| match error {
            CookError::Texture { path: p, source } if p == path => *source,
            other => panic!("expected a texture error for {}, got {other:?}", path.display()),
        };
        let error = texture_error(tree.try_cook(Cook::Desktop, false).unwrap_err());
        assert!(
            matches!(error, TextureError::Channels { class: "normal", needed: 2, found: 1 }),
            "{error:?}"
        );
        // A file that isn't the image its extension says.
        fs::write(&path, b"not a png").unwrap();
        let error = texture_error(tree.try_cook(Cook::Desktop, false).unwrap_err());
        assert!(matches!(error, TextureError::Import(ImageImportError::Decode(_))), "{error:?}");
    }
    /// A large texture splits at its tail's top by M5 M0's rule, on both cooks, at every block size a
    /// texture may choose and at sizes that aren't powers of two, and its tail and levels hold the whole
    /// cook's levels, level for level. What the plan says from the size alone is what the cook does.
    #[test]
    fn a_large_texture_splits_into_a_tail_and_levels_that_reassemble_to_the_whole_cook() {
        use AstcBlock::*;
        let color = |astc_block| TextureClass::Color(ColorSettings { mips: true, astc_block });
        let normal =
            |astc_block| TextureClass::Normal(NormalSettings { astc_block, ..NormalSettings::default() });
        let hdr = TextureClass::Hdr(HdrSettings::default());
        // (class, cook, size, levels above the tail).
        let cases = [
            (color(B4x4), Cook::Desktop, (512, 256), 2),
            // 1000 × 600 halves once in whole 4 × 4 blocks; 250 × 150 isn't.
            (color(B4x4), Cook::Desktop, (1000, 600), 1),
            (color(B4x4), Cook::Mobile, (512, 512), 2),
            (color(B5x5), Cook::Mobile, (640, 320), 3),
            (color(B6x6), Cook::Mobile, (768, 384), 3),
            // 5 × 2^2 doesn't divide 330, so the tail is 165 × 165, over 128.
            (color(B5x5), Cook::Mobile, (330, 330), 1),
            (normal(B8x8), Cook::Mobile, (512, 256), 2),
            (hdr, Cook::Desktop, (256, 256), 1),
            // RGB9E5, one texel a block: halving exactly is the rule, down to 75 × 50.
            (hdr, Cook::Mobile, (300, 200), 2),
            // What stays whole: small, without mips, or a class that decides tones.
            (color(B4x4), Cook::Desktop, (128, 128), 0),
            (
                TextureClass::Color(ColorSettings { mips: false, ..ColorSettings::default() }),
                Cook::Desktop,
                (512, 512),
                0,
            ),
            (TextureClass::Ilm(IlmSettings::default()), Cook::Desktop, (512, 512), 0),
            (TextureClass::Sdf(SdfSettings::default()), Cook::Mobile, (512, 512), 0),
        ];
        let texture = AssetId::from_bytes([3; 16]);
        for (class, cook, (width, height), above) in cases {
            let name = format!("{} {cook:?} {width}x{height}", class.name());
            let settings = settings(class);
            let cooked = super::cook(&gradient(width, height), &settings, cook).unwrap();
            assert_eq!(cooked.levels_above(&settings), above, "{name}");
            assert_eq!(levels_above(&settings, cook, width, height), above, "{name}: the plan agrees");

            let whole_file = cooked.to_ktx2();
            let whole = Texture::from_ktx2(&whole_file).unwrap();
            let tail_file = cooked.tail(above);
            let tail = TextureTail::from_ktx2(&tail_file).unwrap();
            assert_eq!((tail.above, tail.whole()), (above, cooked.desc), "{name}");
            if above == 0 {
                assert!(tail_file == whole_file, "{name}: a texture that stays whole cooks as it did");
            }
            // The top is the first level of 128 or less, or the deepest that can be a top before it.
            if above > 0 {
                let longer = |level| {
                    let (width, height) = cooked.desc.level_extent(level);
                    width.max(height)
                };
                assert!(longer(above - 1) > 128, "{name}: no deeper than the first small level");
                assert!(longer(above) <= 128 || !can_split_deeper(&cooked.desc, above), "{name}");
            }
            let mut levels = Vec::new();
            for level in 0..above {
                let bytes = cooked.level(texture, level).unwrap();
                let read = TextureLevel::read(&bytes).unwrap();
                assert_eq!(
                    (read.texture(), read.level(), read.extent(), read.format()),
                    (texture, level, cooked.desc.level_extent(level), cooked.desc.format),
                    "{name}"
                );
                levels.push(read.data().to_vec());
            }
            levels.extend(tail.texture.levels.iter().map(|level| level.to_vec()));
            let expected: Vec<Vec<u8>> = whole.levels.iter().map(|level| level.to_vec()).collect();
            assert!(levels == expected, "{name}: tail and levels are the whole cook's levels");
        }
    }

    /// Whether the texture of shape `desc` could have split deeper than `above` and still had a top
    /// over 128 px: the rule stops at the first small level, or the deepest that can be a top.
    fn can_split_deeper(desc: &TextureDesc, above: u32) -> bool {
        sapphire_assets::texture::can_be_top(desc, above + 1)
    }

    /// A content tree's large texture cooks to its tail and levels, each with its derived ID, and cooks
    /// again to the same bytes.
    #[test]
    fn content_trees_cook_large_textures_into_tails_and_levels() {
        let tree = Tree::new("texture_levels");
        let rgba = ::image::RgbaImage::from_fn(512, 256, |x, y| {
            ::image::Rgba([(x / 2) as u8, y as u8, (x ^ y) as u8, 255])
        });
        let png = tree.source().join("characters/large.png");
        write_image(&png, rgba.into(), ::image::ImageFormat::Png);
        for cook in [Cook::Desktop, Cook::Mobile] {
            let report = tree.cook(cook, true);
            let id = meta::read(&sidecar_path(&png)).unwrap().id;
            let out = tree.out(cook);
            let output =
                |id| report.assets.iter().find(|asset| asset.id == id).map(|asset| asset.output.clone());
            assert_eq!(output(id), Some(out.join("characters/large.ktx2")));
            assert_eq!(output(TextureLevel::id(id, 0)), Some(out.join("characters/large.mip0.smip")));
            assert_eq!(output(TextureLevel::id(id, 1)), Some(out.join("characters/large.mip1.smip")));
            assert_eq!(output(TextureLevel::id(id, 2)), None, "the tail's top is 128 × 64");
            assert_eq!(report.assets.len(), 6, "the three small textures stay whole");
            let tail = fs::read(out.join("characters/large.ktx2")).unwrap();
            assert_eq!(TextureTail::from_ktx2(&tail).unwrap().above, 2);
            let bytes: Vec<Vec<u8>> =
                report.assets.iter().map(|asset| fs::read(&asset.output).unwrap()).collect();
            // Without the cache, every part cooks again, to the same bytes.
            let again = tree.cook(cook, false);
            assert_eq!(statuses(&again), [CookStatus::Cooked; 6]);
            let rewritten: Vec<Vec<u8>> =
                again.assets.iter().map(|asset| fs::read(&asset.output).unwrap()).collect();
            assert!(rewritten == bytes, "{cook:?}");
            assert_eq!(statuses(&tree.cook(cook, true)), [CookStatus::UpToDate; 6]);
        }
    }

    #[test]
    fn owned_preparation_preserves_every_planned_level() {
        for class in [
            TextureClass::default(),
            TextureClass::Normal(Default::default()),
            TextureClass::Mask(Default::default()),
            TextureClass::Ramp(Default::default()),
            TextureClass::Ilm(Default::default()),
            TextureClass::Sdf(Default::default()),
            TextureClass::Hdr(Default::default()),
        ] {
            for cook in [Cook::Desktop, Cook::Mobile] {
                let (target, _) = format(class, cook, ChannelLayout::Rgba);
                let (block_width, block_height) = target.block_dimensions();
                // Compressed bases must contain whole blocks, although their lower mips need
                // not. 12 × 20 reaches an odd 3 × 5 mip; uncompressed classes also accept 1 × 1
                // and 7 × 5 bases. Keep refusal parity alongside every successful texel comparison.
                for (width, height) in [(1, 1), (7, 5), (12, 20), (16, 16)] {
                    let source = gradient(width, height);
                    let settings = settings(class);
                    let borrowed = prepare(&source, &settings, cook);
                    let owned = prepare_owned(source.clone(), &settings, cook);
                    if !width.is_multiple_of(block_width) || !height.is_multiple_of(block_height) {
                        for result in [borrowed, owned] {
                            assert!(
                                matches!(result,
                                    Err(TextureError::Shape(desc, TextureFormatError::NotWholeBlocks {
                                        width: found_width, height: found_height, format,
                                    })) if desc.width == width && desc.height == height
                                        && desc.format == target && found_width == width
                                        && found_height == height && format == target
                                ),
                                "{class:?} {cook:?}: {width} × {height} must refuse partial base blocks"
                            );
                        }
                        continue;
                    }
                    let borrowed = borrowed.unwrap();
                    let owned = owned.unwrap();
                    assert_eq!(owned.desc, borrowed.desc);
                    assert_eq!(owned.levels.len(), borrowed.levels.len());
                    for (a, b) in owned.levels.iter().zip(&borrowed.levels) {
                        assert_eq!((a.width, a.height), (b.width, b.height));
                        let bits = |level: &Level| {
                            level.pixels.iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>()
                        };
                        assert_eq!(bits(a), bits(b));
                    }
                }
            }
        }
    }

    /// A cap drops the chain's top levels down to the first within it, and the levels kept are the
    /// uncapped cook's, byte for byte, in every class and format, at sizes that aren't powers of two and
    /// caps that aren't either. The plan says the same from the size alone, and the other cook doesn't
    /// move.
    #[test]
    fn a_cap_drops_top_levels_and_keeps_the_rest_byte_for_byte() {
        use AstcBlock::*;
        use TextureClass as C;
        let color = |astc_block| C::Color(ColorSettings { mips: true, astc_block });
        // (class, cook, source, cap, levels dropped).
        let cases = [
            (color(B4x4), Cook::Desktop, (64, 32), 16, 2),
            (color(B4x4), Cook::Desktop, (64, 64), 50, 1),
            // 40 × 24 halves to 20 × 12, whole 4 × 4 blocks.
            (color(B4x4), Cook::Desktop, (40, 24), 20, 1),
            (color(B4x4), Cook::Mobile, (64, 64), 64, 0),
            (color(B4x4), Cook::Mobile, (64, 64), 4096, 0),
            (color(B6x6), Cook::Mobile, (192, 96), 48, 2),
            (C::Normal(NormalSettings::default()), Cook::Desktop, (64, 64), 8, 3),
            (
                C::Normal(NormalSettings { astc_block: B8x8, ..NormalSettings::default() }),
                Cook::Mobile,
                (128, 64),
                64,
                1,
            ),
            (
                C::Mask(MaskSettings { channels: MaskChannels::One, ..MaskSettings::default() }),
                Cook::Desktop,
                (32, 32),
                4,
                3,
            ),
            (C::Mask(MaskSettings::default()), Cook::Mobile, (32, 16), 16, 1),
            (C::Ilm(IlmSettings::default()), Cook::Desktop, (32, 32), 16, 1),
            (C::Sdf(SdfSettings::default()), Cook::Mobile, (32, 32), 16, 1),
            (C::Hdr(HdrSettings::default()), Cook::Desktop, (32, 16), 8, 2),
            // Uncompressed levels take any size: RGB9E5 down to 3 × 2, a ramp's 7 × 3 to 3 × 1.
            (C::Hdr(HdrSettings::default()), Cook::Mobile, (24, 16), 3, 3),
            (C::Ramp(RampSettings { mips: true }), Cook::Desktop, (7, 3), 3, 1),
        ];
        for (class, cook, (width, height), cap, dropped) in cases {
            let name = format!("{} {cook} {width}x{height} capped at {cap}", class.name());
            let source = gradient(width, height);
            let whole = super::cook(&source, &settings(class), cook).unwrap();
            let settings = capped(class, cook, cap);
            let cooked = super::cook(&source, &settings, cook).unwrap();
            assert_eq!(cooked.desc, below(&whole.desc, dropped), "{name}");
            assert!(
                cooked.levels == whole.levels[dropped as usize..],
                "{name}: the kept levels are the whole cook's"
            );
            let longer = |level| {
                let (width, height) = whole.desc.level_extent(level);
                width.max(height)
            };
            assert!(longer(dropped) <= cap, "{name}");
            assert!(dropped == 0 || longer(dropped - 1) > cap, "{name}: it dropped no level within the cap");
            let (top_width, top_height) = (cooked.desc.width, cooked.desc.height);
            if dropped == 0 {
                assert!(
                    cooked.to_ktx2() == whole.to_ktx2(),
                    "{name}: a cap the source is within changes nothing"
                );
            }
            // The plan from the size alone.
            assert_eq!(
                cooked_size(&settings, cook, width, height).unwrap(),
                (top_width, top_height),
                "{name}"
            );
            assert_eq!(
                levels_above(&settings, cook, width, height),
                cooked.levels_above(&settings),
                "{name}"
            );
            // A cap on one cook is nothing to the other.
            let other = Cook::ALL.into_iter().find(|&other| other != cook).unwrap();
            assert_eq!(
                super::cook(&source, &settings, other).unwrap(),
                super::cook(&source, &TextureSettings::from(class), other).unwrap(),
                "{name}: on {other}"
            );
        }
    }

    /// The level a cap lands on becomes the texture's top, so it must be whole blocks: a cap that lands
    /// between them fails the cook, and the plan says the same.
    #[test]
    fn a_cap_must_land_on_a_level_of_whole_blocks() {
        let color = |astc_block| TextureClass::Color(ColorSettings { mips: true, astc_block });
        // (class, cook, source, cap, the level it lands on, that level's size).
        let cases = [
            (color(AstcBlock::B4x4), Cook::Desktop, (36, 36), 20, 1, (18, 18)),
            (color(AstcBlock::B6x6), Cook::Mobile, (72, 36), 18, 2, (18, 9)),
        ];
        for (class, cook, (width, height), cap, landed, extent) in cases {
            let settings = capped(class, cook, cap);
            let refused = |error: TextureError| match error {
                TextureError::CapLevel {
                    cook: c,
                    cap: n,
                    level,
                    source: TextureFormatError::NotWholeBlocks { width, height, .. },
                } => (c, n, level, (width, height)) == (cook, cap, landed, extent),
                _ => false,
            };
            let error = super::cook(&gradient(width, height), &settings, cook).unwrap_err();
            assert!(refused(error), "{cook} {width}x{height} capped at {cap}");
            let error = cooked_size(&settings, cook, width, height).unwrap_err();
            assert!(refused(error), "{cook} {width}x{height} capped at {cap}: the plan");
            assert_eq!(levels_above(&settings, cook, width, height), 0);
        }
    }

    /// Every cook caps what it stores at what every device of its tier loads (M6 Z3): an 8192 source with no
    /// `max_size` stores 4096 on mobile and its whole size on desktop, a cap over the limit is held to it, and a
    /// texture with no mips over it fails its cook, since nothing smaller is there to store.
    #[test]
    fn every_cook_caps_a_texture_at_what_its_devices_load() {
        let color = settings(TextureClass::Color(ColorSettings::default()));
        assert_eq!(cooked_size(&color, Cook::Mobile, 8192, 8192).unwrap(), (4096, 4096));
        assert_eq!(cooked_size(&color, Cook::Desktop, 8192, 8192).unwrap(), (8192, 8192));
        assert_eq!(cooked_size(&color, Cook::Desktop, 16384, 8192).unwrap(), (8192, 4096));
        let asked =
            TextureSettings { max_size: MaxSize { desktop: None, mobile: NonZeroU32::new(8192) }, ..color };
        assert_eq!(cooked_size(&asked, Cook::Mobile, 8192, 8192).unwrap(), (4096, 4096), "held to the limit");
        assert_eq!(cooked_size(&color, Cook::Mobile, 4096, 1024).unwrap(), (4096, 1024), "within it");

        // A ramp has no mips: past the limit it can't be stored, and the cook says why.
        let ramp = settings(TextureClass::Ramp(RampSettings::default()));
        let wide = gradient(4100, 4);
        let error = cook(&wide, &ramp, Cook::Mobile).unwrap_err();
        assert!(
            matches!(
                error,
                TextureError::OverLimit { cook: Cook::Mobile, limit: 4096, width: 4100, height: 4 }
            ),
            "{error:?}"
        );
        assert!(error.to_string().contains("make it at most 4096 a side"), "{error}");
        assert!(matches!(cooked_size(&ramp, Cook::Mobile, 4100, 4), Err(TextureError::OverLimit { .. })));
        assert_eq!(cook(&wide, &ramp, Cook::Desktop).unwrap().desc.width, 4100);
    }

    /// Dropping levels is the one way a cook shrinks a texture, so a texture without mips that is over
    /// its cap fails its cook rather than shipping over it, and one within its cap cooks as it did.
    #[test]
    fn a_cap_over_a_texture_without_mips_fails_and_one_within_it_changes_nothing() {
        let flat = TextureClass::Color(ColorSettings { mips: false, ..ColorSettings::default() });
        let source = gradient(64, 32);
        let error = cook(&source, &capped(flat, Cook::Mobile, 32), Cook::Mobile).unwrap_err();
        assert!(
            matches!(error, TextureError::OverCap { cook: Cook::Mobile, cap: 32, width: 64, height: 32 }),
            "{error:?}"
        );
        assert!(cooked_size(&capped(flat, Cook::Mobile, 32), Cook::Mobile, 64, 32).is_err());
        for (class, cap) in [(flat, 64), (TextureClass::Ramp(RampSettings::default()), 1024)] {
            assert_eq!(
                cook(&source, &capped(class, Cook::Mobile, cap), Cook::Mobile).unwrap(),
                cook(&source, &settings(class), Cook::Mobile).unwrap(),
                "{}",
                class.name()
            );
        }
    }

    /// A capped texture splits into its tail and levels from its new top, and they hold the uncapped
    /// cook's levels below the cap.
    #[test]
    fn a_capped_texture_splits_from_its_new_top() {
        let class = TextureClass::Color(ColorSettings::default());
        let source = gradient(512, 256);
        let whole = cook(&source, &settings(class), Cook::Mobile).unwrap();
        assert_eq!(whole.levels_above(&settings(class)), 2);
        let settings = capped(class, Cook::Mobile, 256);
        let cooked = cook(&source, &settings, Cook::Mobile).unwrap();
        // 256 × 128 above a tail whose top is 128 × 64.
        assert_eq!(cooked.levels_above(&settings), 1);
        assert_eq!(levels_above(&settings, Cook::Mobile, 512, 256), 1);
        let tail = cooked.tail(1);
        let tail = TextureTail::from_ktx2(&tail).unwrap();
        assert_eq!((tail.above, tail.whole()), (1, cooked.desc));
        let level = cooked.level(AssetId::from_bytes([5; 16]), 0).unwrap();
        let level = TextureLevel::read(&level).unwrap();
        assert_eq!((level.level(), level.extent()), (0, (256, 128)));
        assert!(level.data() == whole.levels[1]);
        let kept: Vec<&[u8]> = tail.texture.levels.clone();
        assert!(kept.iter().zip(&whole.levels[2..]).all(|(kept, whole)| *kept == whole.as_slice()));
        assert_eq!(kept.len(), whole.levels.len() - 2);
    }

    #[test]
    fn a_missing_normal_flip_defaults_but_a_typo_is_rejected() {
        use sapphire_serialize::{from_ron, to_ron};
        let id = AssetId::from_bytes([7; 16]);
        let normal = settings(TextureClass::Normal(NormalSettings::default()));
        let meta = AssetMeta::new(id, ImportSettings::Texture(normal));
        let text = to_ron(&meta).unwrap();
        let omitted = text.replace("flip_y: false,", "");
        assert_ne!(omitted, text);
        assert_eq!(from_ron::<AssetMeta>(&omitted).unwrap(), meta);
        let error = from_ron::<AssetMeta>(&text.replace("flip_y", "filp_y")).unwrap_err();
        assert!(error.to_string().contains("filp_y"), "{error}");
    }

    /// A sidecar names `max_size` only when a cook has one, reads it as written by hand, and refuses a
    /// cap of 0 or a cook there isn't.
    #[test]
    fn a_sidecar_writes_max_size_only_when_set() {
        use sapphire_serialize::{from_ron, to_ron};
        let id = AssetId::from_bytes([7; 16]);
        let class = TextureClass::Color(ColorSettings::default());
        let plain = AssetMeta::new(id, ImportSettings::Texture(settings(class)));
        assert!(!to_ron(&plain).unwrap().contains("max_size"));
        let meta = AssetMeta::new(id, ImportSettings::Texture(capped(class, Cook::Mobile, 1024)));
        let text = to_ron(&meta).unwrap();
        assert!(text.contains("max_size"), "{text}");
        assert_eq!(from_ron::<AssetMeta>(&text).unwrap(), meta);

        let sidecar = |max_size: &str| {
            to_ron(&plain).unwrap().replace("importer: Texture((", &format!("importer: Texture(({max_size}"))
        };
        let read = |max_size: &str| from_ron::<AssetMeta>(&sidecar(max_size)).map(|meta| meta.importer);
        assert_eq!(read("max_size: (mobile: 1024), ").unwrap(), meta.importer);
        assert!(read("max_size: (mobile: 0), ").is_err(), "a cap of 0");
        assert!(read("max_size: (tablet: 512), ").is_err(), "a cook there isn't");
    }

    /// A cap is part of its texture's key: setting one recooks that texture alone, on both cooks, and only
    /// the capped cook's bytes move. A desktop cap and a mobile cap of one size are different keys.
    #[test]
    fn a_cap_recooks_its_texture_alone() {
        let tree = Tree::new("texture_caps");
        let before = Cook::ALL.map(|cook| tree.cook(cook, true));
        let class = TextureClass::Color(ColorSettings::default());
        tree.set("characters/albedo.png", capped(class, Cook::Mobile, 16));
        let after = Cook::ALL.map(|cook| tree.cook(cook, true));
        for (cook, (before, after)) in Cook::ALL.into_iter().zip(before.iter().zip(&after)) {
            assert_eq!(
                statuses(after),
                [CookStatus::Cooked, CookStatus::UpToDate, CookStatus::UpToDate],
                "{cook}"
            );
            assert_ne!(after.assets[0].key, before.assets[0].key, "{cook}");
            let (old, new) =
                (fs::read(&before.assets[0].output).unwrap(), fs::read(&after.assets[0].output).unwrap());
            let desc = Texture::from_ktx2(&new).unwrap().desc;
            match cook {
                Cook::Desktop => assert!(new == old, "the desktop cook doesn't move"),
                Cook::Mobile => assert_eq!((desc.width, desc.height), (16, 8)),
            }
        }
        tree.set("characters/albedo.png", capped(class, Cook::Desktop, 16));
        let desktop = tree.cook(Cook::Desktop, true);
        assert_eq!(statuses(&desktop)[0], CookStatus::Cooked);
        assert_ne!(desktop.assets[0].key, after[0].assets[0].key);
        let desc = Texture::from_ktx2(&fs::read(&desktop.assets[0].output).unwrap()).unwrap().desc;
        assert_eq!((desc.width, desc.height), (16, 8));
    }
}
