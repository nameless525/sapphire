//! Cooked texture format: KTX2 (`.ktx2`), as the pipeline's texture cook writes it (M1 A2).
//!
//! A cooked texture is a standard KTX 2.0 file, restricted to what the engine cooks:
//!
//! - One 2D image: no arrays, cubemaps or 3D. Level 0 is at most
//!   [`MAX_TEXTURE_DIMENSION`] on a side and, for block-compressed formats, a whole number of
//!   blocks on each side, which WebGPU (and so wgpu) requires.
//! - One to the full chain of mip levels, each tightly packed (rows of texels or blocks, no row
//!   padding), stored smallest first at the alignment the KTX2 spec asks for.
//! - One of the [`TextureFormat`]s, with the data format descriptor the `ktx2` crate generates
//!   for it, and no supercompression: packs compress their blocks (M1 A4).
//! - Key/value data, sorted by key: `KTXswizzle` when the stored channels aren't the
//!   texture's logical ones ([`Swizzle`]), `KTXwriter`, `SapphireLevelsAbove` when the file is a
//!   tail (below), and `SapphireTextureVersion`, which must be [`TEXTURE_VERSION`].
//!
//! Standard tools read these files (`ktx info`). [`Texture`] borrows its levels from the file's
//! bytes, so reading copies nothing and the renderer uploads the levels as they are.
//!
//! # Tails (M5 M3)
//!
//! The cook splits a texture whose chain reaches above [`TAIL_SIZE`] into a tail and levels, so a
//! texture's top levels can come and go on their own. The tail is the texture's own asset: a file
//! of this format holding the levels from its top down, which any reader takes as the smaller
//! texture it is, and which says in `SapphireLevelsAbove` how many levels above its level 0 the
//! texture has ([`TextureTail::above`]). Each of those is an asset of its own
//! ([`crate::texture_level`]). A texture too small to split, or whose levels can't be tops, stays
//! whole, and its file has no such entry.
//!
//! A texture's top must be whole blocks, as WebGPU asks of level 0, so level k can be a top only
//! when the block's size times 2^k divides both of the base's sides ([`can_be_top`], M5 M0). The
//! tail's top ([`tail_top`]) is the first level of [`TAIL_SIZE`] or less on its longer side, or
//! the deepest level that can be a top where that's larger: a 1000 × 600 BC7 map's tail is its
//! 500 × 300 level and down.
//!
//! **Decision (M1 A2):** KTX2 rather than an engine format. It already is a plain-data
//! container of GPU-ready levels with a self-describing format, tools exist for it, and A4's
//! packs hold it as one blob per texture. The writer lives here, next to the reader, as the
//! `.smesh` one does, so one module owns the format. It is written by hand on top of the
//! `ktx2` crate's header and DFD types because ctt's own KTX2 output can't carry the
//! key/value entries above.

use std::fmt;

use ktx2::dfd;
use ktx2::{Header, LevelIndex};
use serde::{Deserialize, Serialize};

/// Conventional file extension for cooked textures.
pub const TEXTURE_EXTENSION: &str = "ktx2";
/// The cooked texture profile described in the [module docs](self). Bump on any change to
/// it; readers reject files with another version.
pub const TEXTURE_VERSION: u32 = 1;
/// The largest width or height a cooked texture may have. Devices may support less: the
/// renderer checks its own limit when uploading.
pub const MAX_TEXTURE_DIMENSION: u32 = 16384;

/// Key/value entry holding [`TEXTURE_VERSION`] as decimal text.
const VERSION_KEY: &str = "SapphireTextureVersion";
/// The standard key naming the program that wrote the file. Constant, so a texture's bytes
/// don't depend on the pipeline's build.
const WRITER_KEY: &str = "KTXwriter";
const WRITER: &str = "sapphire_pipeline";
/// The standard key for a component mapping, as four characters from `rgba01`.
const SWIZZLE_KEY: &str = "KTXswizzle";
/// Key/value entry holding a tail's [`TextureTail::above`] as decimal text, written only when
/// it isn't 0.
const LEVELS_ABOVE_KEY: &str = "SapphireLevelsAbove";

/// The longest side a tail's top may have, unless no smaller level can be a top
/// ([`tail_top`]).
pub const TAIL_SIZE: u32 = 128;

// Level data is written and read as little-endian bytes, which KTX2 specifies.
const _: () = assert!(cfg!(target_endian = "little"), "cooked textures assume a little-endian target");

/// ASTC block footprints the mobile cook writes. Larger blocks store fewer bits per texel.
/// Texture sidecars name them with serde (`astc_block: B6x6`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AstcBlock {
    /// 8 bits per texel: the highest quality.
    B4x4,
    /// 5.12 bits per texel.
    B5x5,
    /// 3.56 bits per texel.
    B6x6,
    /// 2 bits per texel.
    B8x8,
}

impl AstcBlock {
    /// Width and height of one block in texels.
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::B4x4 => (4, 4),
            Self::B5x5 => (5, 5),
            Self::B6x6 => (6, 6),
            Self::B8x8 => (8, 8),
        }
    }
}

/// The formats cooked textures are stored in. Each maps to one `VkFormat` (in the KTX2
/// header) and one wgpu format (in `sapphire_render`); the names follow wgpu's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureFormat {
    /// 8-bit sRGB RGBA with linear alpha, uncompressed: ramps, which block compression bands.
    Rgba8UnormSrgb,
    /// 8-bit single channel: SDF face maps on mobile.
    R8Unorm,
    /// 8-bit two channels: two-channel SDF face maps on mobile.
    Rg8Unorm,
    /// 16-bit single channel: SDF face maps on desktop. Needs wgpu's
    /// `TEXTURE_FORMAT_16BIT_NORM`.
    R16Unorm,
    /// 16-bit two channels: two-channel SDF face maps on desktop. Needs
    /// `TEXTURE_FORMAT_16BIT_NORM`.
    Rg16Unorm,
    /// Half-float RGBA: HDR on mobile, where ASTC has no HDR profile wgpu can rely on.
    Rgba16Float,
    /// RGB with a shared 5-bit exponent and 9-bit mantissas, 32 bits per texel: the compact HDR
    /// format on mobile. Unsigned, no alpha.
    Rgb9e5Ufloat,
    /// BC4: one channel. Single-channel masks on desktop.
    Bc4RUnorm,
    /// BC5: two channels. Normal maps (X, Y) and two-channel masks on desktop.
    Bc5RgUnorm,
    /// BC6H, unsigned half-float RGB: HDR on desktop.
    Bc6hRgbUfloat,
    /// BC7, linear RGBA: ILM maps and three- or four-channel masks on desktop.
    Bc7RgbaUnorm,
    /// BC7, sRGB RGBA: color on desktop.
    Bc7RgbaUnormSrgb,
    /// ASTC LDR: everything block-compressed on mobile. `srgb` decodes RGB from sRGB.
    Astc { block: AstcBlock, srgb: bool },
}

impl TextureFormat {
    /// Every format, in a stable order.
    pub const ALL: [Self; 20] = [
        Self::Rgba8UnormSrgb,
        Self::R8Unorm,
        Self::Rg8Unorm,
        Self::R16Unorm,
        Self::Rg16Unorm,
        Self::Rgba16Float,
        Self::Rgb9e5Ufloat,
        Self::Bc4RUnorm,
        Self::Bc5RgUnorm,
        Self::Bc6hRgbUfloat,
        Self::Bc7RgbaUnorm,
        Self::Bc7RgbaUnormSrgb,
        Self::Astc { block: AstcBlock::B4x4, srgb: false },
        Self::Astc { block: AstcBlock::B4x4, srgb: true },
        Self::Astc { block: AstcBlock::B5x5, srgb: false },
        Self::Astc { block: AstcBlock::B5x5, srgb: true },
        Self::Astc { block: AstcBlock::B6x6, srgb: false },
        Self::Astc { block: AstcBlock::B6x6, srgb: true },
        Self::Astc { block: AstcBlock::B8x8, srgb: false },
        Self::Astc { block: AstcBlock::B8x8, srgb: true },
    ];

    /// Width and height of one block in texels: 1×1 for uncompressed formats.
    pub fn block_dimensions(self) -> (u32, u32) {
        match self {
            Self::Bc4RUnorm
            | Self::Bc5RgUnorm
            | Self::Bc6hRgbUfloat
            | Self::Bc7RgbaUnorm
            | Self::Bc7RgbaUnormSrgb => (4, 4),
            Self::Astc { block, .. } => block.dimensions(),
            _ => (1, 1),
        }
    }

    /// Bytes per block, or per texel for uncompressed formats.
    pub fn block_bytes(self) -> u32 {
        match self {
            Self::R8Unorm => 1,
            Self::Rg8Unorm | Self::R16Unorm => 2,
            Self::Rgba8UnormSrgb | Self::Rg16Unorm | Self::Rgb9e5Ufloat => 4,
            Self::Rgba16Float | Self::Bc4RUnorm => 8,
            Self::Bc5RgUnorm
            | Self::Bc6hRgbUfloat
            | Self::Bc7RgbaUnorm
            | Self::Bc7RgbaUnormSrgb
            | Self::Astc { .. } => 16,
        }
    }

    /// Whether texels are stored in blocks larger than one texel.
    pub fn is_compressed(self) -> bool {
        self.block_dimensions() != (1, 1)
    }

    /// Whether sampling decodes RGB from sRGB to linear.
    pub fn is_srgb(self) -> bool {
        matches!(self, Self::Rgba8UnormSrgb | Self::Bc7RgbaUnormSrgb | Self::Astc { srgb: true, .. })
    }

    /// Bytes of one tightly packed `width × height` image: whole blocks, no row padding.
    pub fn image_byte_len(self, width: u32, height: u32) -> u64 {
        let (block_width, block_height) = self.block_dimensions();
        u64::from(width.div_ceil(block_width))
            * u64::from(height.div_ceil(block_height))
            * u64::from(self.block_bytes())
    }

    /// The format's `VkFormat` value, as the KTX2 header stores it.
    pub fn vk_format(self) -> u32 {
        self.ktx2().value()
    }

    /// The format with this `VkFormat` value, if it is one Sapphire cooks.
    pub fn from_vk_format(value: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|format| format.vk_format() == value)
    }

    fn ktx2(self) -> ktx2::Format {
        use ktx2::Format as F;
        match self {
            Self::Rgba8UnormSrgb => F::R8G8B8A8_SRGB,
            Self::R8Unorm => F::R8_UNORM,
            Self::Rg8Unorm => F::R8G8_UNORM,
            Self::R16Unorm => F::R16_UNORM,
            Self::Rg16Unorm => F::R16G16_UNORM,
            Self::Rgba16Float => F::R16G16B16A16_SFLOAT,
            Self::Rgb9e5Ufloat => F::E5B9G9R9_UFLOAT_PACK32,
            Self::Bc4RUnorm => F::BC4_UNORM_BLOCK,
            Self::Bc5RgUnorm => F::BC5_UNORM_BLOCK,
            Self::Bc6hRgbUfloat => F::BC6H_UFLOAT_BLOCK,
            Self::Bc7RgbaUnorm => F::BC7_UNORM_BLOCK,
            Self::Bc7RgbaUnormSrgb => F::BC7_SRGB_BLOCK,
            Self::Astc { block, srgb } => match (block, srgb) {
                (AstcBlock::B4x4, false) => F::ASTC_4x4_UNORM_BLOCK,
                (AstcBlock::B4x4, true) => F::ASTC_4x4_SRGB_BLOCK,
                (AstcBlock::B5x5, false) => F::ASTC_5x5_UNORM_BLOCK,
                (AstcBlock::B5x5, true) => F::ASTC_5x5_SRGB_BLOCK,
                (AstcBlock::B6x6, false) => F::ASTC_6x6_UNORM_BLOCK,
                (AstcBlock::B6x6, true) => F::ASTC_6x6_SRGB_BLOCK,
                (AstcBlock::B8x8, false) => F::ASTC_8x8_UNORM_BLOCK,
                (AstcBlock::B8x8, true) => F::ASTC_8x8_SRGB_BLOCK,
            },
        }
    }

    /// The format's data format descriptor and KTX2 `typeSize`.
    fn dfd(self) -> (dfd::Basic, u32) {
        dfd::Basic::from_format(self.ktx2()).expect("the ktx2 crate describes every TextureFormat")
    }
}

/// Where a shader reads one logical channel from: a sampled channel or a constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Component {
    R,
    G,
    B,
    A,
    Zero,
    One,
}

impl Component {
    fn to_ktx(self) -> u8 {
        match self {
            Self::R => b'r',
            Self::G => b'g',
            Self::B => b'b',
            Self::A => b'a',
            Self::Zero => b'0',
            Self::One => b'1',
        }
    }

    fn from_ktx(byte: u8) -> Option<Self> {
        Some(match byte {
            b'r' => Self::R,
            b'g' => Self::G,
            b'b' => Self::B,
            b'a' => Self::A,
            b'0' => Self::Zero,
            b'1' => Self::One,
            _ => return None,
        })
    }
}

/// How a texture's logical RGBA channels are read from what sampling it returns.
///
/// Usually the identity. ASTC stores two-channel data (normal maps, two-channel masks) as
/// luminance plus alpha, which samples as `(x, x, x, y)`; its swizzle `ra01` turns that back
/// into the `(x, y, 0, 1)` a BC5 texture samples as, so materials (M1 A3) read both cooks the
/// same way once they apply it. wgpu views can't swizzle, so shaders do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Swizzle(pub [Component; 4]);

impl Swizzle {
    pub const IDENTITY: Self = Self([Component::R, Component::G, Component::B, Component::A]);

    /// The logical channels of a texel that sampled as `sampled`.
    pub fn apply(self, sampled: [f32; 4]) -> [f32; 4] {
        self.0.map(|component| match component {
            Component::R => sampled[0],
            Component::G => sampled[1],
            Component::B => sampled[2],
            Component::A => sampled[3],
            Component::Zero => 0.0,
            Component::One => 1.0,
        })
    }

    /// The `KTXswizzle` text: four of `rgba01`.
    pub fn to_ktx(self) -> [u8; 4] {
        self.0.map(Component::to_ktx)
    }

    /// The swizzle `KTXswizzle` text spells, or `None` if it isn't four of `rgba01`.
    pub fn from_ktx(text: &[u8]) -> Option<Self> {
        let chars: [u8; 4] = text.try_into().ok()?;
        let mut components = [Component::R; 4];
        for (component, byte) in components.iter_mut().zip(chars) {
            *component = Component::from_ktx(byte)?;
        }
        Some(Self(components))
    }
}

impl Default for Swizzle {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl fmt::Display for Swizzle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.to_ktx().iter().try_for_each(|&byte| fmt::Write::write_char(f, char::from(byte)))
    }
}

/// The number of levels in a full mip chain for a `width × height` image, down to 1×1.
pub const fn full_mip_count(width: u32, height: u32) -> u32 {
    let longer = if width > height { width } else { height };
    let longer = if longer == 0 { 1 } else { longer };
    u32::BITS - longer.leading_zeros()
}

/// Whether level `level` of a texture of shape `desc` can be the top of a texture: the block's
/// size times 2^`level` divides both of the base's sides, so the level is whole blocks and
/// every level below it is the base's halved as many times again (M5 M0).
pub fn can_be_top(desc: &TextureDesc, level: u32) -> bool {
    let (block_width, block_height) = desc.format.block_dimensions();
    let divides =
        |block: u32, side: u32| block.checked_shl(level).is_some_and(|step| side.is_multiple_of(step));
    level < desc.mip_level_count && divides(block_width, desc.width) && divides(block_height, desc.height)
}

/// The level a texture of shape `desc` splits at: the top of its tail, and so how many of its
/// levels lie above the tail. It is the first level of [`TAIL_SIZE`] or less on its longer side
/// (the last level, if none is), unless a level before that is the deepest that can be a top
/// ([`can_be_top`]). 0 means the texture stays whole.
pub fn tail_top(desc: &TextureDesc) -> u32 {
    let small = (0..desc.mip_level_count)
        .find(|&level| {
            let (width, height) = desc.level_extent(level);
            width.max(height) <= TAIL_SIZE
        })
        .unwrap_or(desc.mip_level_count.saturating_sub(1));
    // Whatever can be a top, every level before it can be too.
    (0..=small).take_while(|&level| can_be_top(desc, level)).last().unwrap_or(0)
}

/// A tier's top for an atlas: its whole chain, or its levels from half its side (M6 N4b, generalized by W16b).
/// This crate only names it and prices an effects atlas's layers by it ([`AtlasTop::bytes`]); the stage applies
/// it, to the effects atlas by the layers it builds and to the impostor atlases by holding or not holding the
/// level their cook splits off above the tail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AtlasTop {
    /// Every level, from the cook's top.
    #[default]
    Whole,
    /// From half the cook's top down.
    Half,
}

impl AtlasTop {
    /// The first level it takes.
    pub const fn first_level(self) -> u32 {
        match self {
            Self::Whole => 0,
            Self::Half => 1,
        }
    }
}

/// A texture's shape: everything except its texel data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDesc {
    pub format: TextureFormat,
    /// Level 0's size in texels.
    pub width: u32,
    pub height: u32,
    /// Levels stored, from 1 to [`full_mip_count`]. Level `i` is `width >> i` by
    /// `height >> i`, each at least 1.
    pub mip_level_count: u32,
    pub swizzle: Swizzle,
}

impl TextureDesc {
    /// The size of `level` in texels.
    pub fn level_extent(&self, level: u32) -> (u32, u32) {
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    /// The size of `level`'s data in bytes.
    pub fn level_byte_len(&self, level: u32) -> u64 {
        let (width, height) = self.level_extent(level);
        self.format.image_byte_len(width, height)
    }

    /// Checks the rules in the [module docs](self) that the shape alone decides.
    pub fn validate(&self) -> Result<(), TextureFormatError> {
        let (width, height) = (self.width, self.height);
        if !(1..=MAX_TEXTURE_DIMENSION).contains(&width) || !(1..=MAX_TEXTURE_DIMENSION).contains(&height) {
            return Err(TextureFormatError::InvalidSize { width, height });
        }
        let (block_width, block_height) = self.format.block_dimensions();
        if !width.is_multiple_of(block_width) || !height.is_multiple_of(block_height) {
            return Err(TextureFormatError::NotWholeBlocks { width, height, format: self.format });
        }
        let max = full_mip_count(width, height);
        if !(1..=max).contains(&self.mip_level_count) {
            return Err(TextureFormatError::InvalidLevelCount { count: self.mip_level_count, max });
        }
        Ok(())
    }
}

/// A cooked texture: its shape and the bytes of each mip level, largest first. Borrows the
/// level data, from a cooked file ([`Self::from_ktx2`]) or from the cooker's buffers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture<'a> {
    pub desc: TextureDesc,
    /// `desc.mip_level_count` levels, each [`TextureDesc::level_byte_len`] bytes.
    pub levels: Vec<&'a [u8]>,
}

/// Errors from reading, writing or validating a cooked texture.
#[derive(Debug, thiserror::Error)]
pub enum TextureFormatError {
    #[error("not a valid KTX2 file")]
    Container(#[source] ktx2::ParseError),
    #[error("VkFormat {0} is not a format Sapphire cooks")]
    UnsupportedFormat(u32),
    #[error("not a single 2D image (arrays, cubemaps and 3D textures aren't cooked)")]
    NotA2dImage,
    #[error("supercompressed level data is not supported; packs compress cooked data")]
    Supercompressed,
    #[error("no {VERSION_KEY} entry: not a texture the Sapphire pipeline cooked")]
    MissingVersion,
    #[error("texture metadata keys must be unique and sorted")]
    MetadataOrder,
    #[error("unsupported texture version {found:?} (expected {TEXTURE_VERSION})")]
    UnsupportedVersion { found: String },
    #[error("invalid {SWIZZLE_KEY} value {0:?}")]
    InvalidSwizzle(String),
    #[error("the data format descriptor or type size doesn't match {0:?}")]
    DescriptorMismatch(TextureFormat),
    #[error("size {width}x{height} is empty or larger than {MAX_TEXTURE_DIMENSION}")]
    InvalidSize { width: u32, height: u32 },
    #[error("size {width}x{height} isn't a whole number of {format:?} blocks, which WebGPU requires")]
    NotWholeBlocks { width: u32, height: u32, format: TextureFormat },
    #[error("{count} mip levels; a texture this size has 1 to {max}")]
    InvalidLevelCount { count: u32, max: u32 },
    #[error("mip level {level} has {found} bytes, expected {expected}")]
    LevelSize { level: u32, expected: u64, found: u64 },
    #[error("invalid {LEVELS_ABOVE_KEY} value {0:?}")]
    InvalidLevelsAboveText(String),
    #[error("{0} levels above this texture don't make a texture a cook could have split here")]
    InvalidLevelsAbove(u32),
}

impl<'a> Texture<'a> {
    /// Checks every structural invariant the renderer relies on.
    pub fn validate(&self) -> Result<(), TextureFormatError> {
        self.desc.validate()?;
        let found = u32::try_from(self.levels.len()).unwrap_or(u32::MAX);
        if found != self.desc.mip_level_count {
            let max = full_mip_count(self.desc.width, self.desc.height);
            return Err(TextureFormatError::InvalidLevelCount { count: found, max });
        }
        for (level, data) in (0..).zip(&self.levels) {
            let expected = self.desc.level_byte_len(level);
            if data.len() as u64 != expected {
                return Err(TextureFormatError::LevelSize { level, expected, found: data.len() as u64 });
            }
        }
        Ok(())
    }

    /// Writes the texture as a KTX2 file. The bytes depend only on the texture, so equal
    /// textures write equal files.
    pub fn to_ktx2(&self) -> Result<Vec<u8>, TextureFormatError> {
        self.write_ktx2(0)
    }

    /// Writes the texture as a KTX2 file whose texture has `above` levels above it.
    fn write_ktx2(&self, above: u32) -> Result<Vec<u8>, TextureFormatError> {
        self.validate()?;
        let desc = &self.desc;
        let (dfd, type_size) = desc.format.dfd();
        let dfd = dfd_section(dfd);
        let kvd = key_value_data(desc.swizzle, above);

        let level_count = self.levels.len();
        let dfd_offset = Header::LENGTH + level_count * LevelIndex::LENGTH;
        let kvd_offset = dfd_offset + dfd.len();
        // KTX2 §3.9.7: levels start at multiples of lcm(texel block size, 4). Block sizes are
        // powers of two, so that is the larger of the two.
        let alignment = (desc.format.block_bytes() as usize).max(4);
        // Levels are stored smallest first, so a reader streaming the file gets usable low
        // mips early.
        let mut index =
            vec![LevelIndex { byte_offset: 0, byte_length: 0, uncompressed_byte_length: 0 }; level_count];
        let mut offset = kvd_offset + kvd.len();
        for (entry, data) in index.iter_mut().zip(&self.levels).rev() {
            offset = offset.next_multiple_of(alignment);
            let len = data.len() as u64;
            *entry =
                LevelIndex { byte_offset: offset as u64, byte_length: len, uncompressed_byte_length: len };
            offset += data.len();
        }

        let header = Header {
            format: Some(desc.format.ktx2()),
            type_size,
            pixel_width: desc.width,
            pixel_height: desc.height,
            pixel_depth: 0,
            layer_count: 0,
            face_count: 1,
            level_count: desc.mip_level_count,
            supercompression_scheme: None,
            index: ktx2::Index {
                dfd_byte_offset: to_u32(dfd_offset),
                dfd_byte_length: to_u32(dfd.len()),
                kvd_byte_offset: to_u32(kvd_offset),
                kvd_byte_length: to_u32(kvd.len()),
                sgd_byte_offset: 0,
                sgd_byte_length: 0,
            },
        };

        let mut out = Vec::with_capacity(offset);
        out.extend_from_slice(&header.as_bytes());
        for entry in &index {
            out.extend_from_slice(&entry.as_bytes());
        }
        out.extend_from_slice(&dfd);
        out.extend_from_slice(&kvd);
        for (entry, data) in index.iter().zip(&self.levels).rev() {
            out.resize(entry.byte_offset as usize, 0);
            out.extend_from_slice(data);
        }
        Ok(out)
    }

    /// Parses and validates a cooked KTX2 file. The levels borrow from `bytes`, which needs no
    /// particular alignment. A tail reads as the smaller texture it is ([`TextureTail`]).
    pub fn from_ktx2(bytes: &'a [u8]) -> Result<Self, TextureFormatError> {
        TextureTail::from_ktx2(bytes).map(|tail| tail.texture)
    }

    /// [`Self::from_ktx2`], with the levels above the file's texture that its key/value data
    /// names.
    fn read_ktx2(bytes: &'a [u8]) -> Result<(Self, u32), TextureFormatError> {
        let truncated = || TextureFormatError::Container(ktx2::ParseError::UnexpectedEnd);
        let header = bytes.first_chunk::<{ Header::LENGTH }>().ok_or_else(truncated)?;
        let header = Header::from_bytes(header).map_err(TextureFormatError::Container)?;
        if header.supercompression_scheme.is_some()
            || header.index.sgd_byte_length != 0
            || header.index.sgd_byte_offset != 0
        {
            return Err(TextureFormatError::Supercompressed);
        }
        if header.pixel_height == 0
            || header.pixel_depth != 0
            || header.layer_count != 0
            || header.face_count != 1
        {
            return Err(TextureFormatError::NotA2dImage);
        }
        let vk_format = header.format.map_or(0, |format| format.value());
        let format = TextureFormat::from_vk_format(vk_format)
            .ok_or(TextureFormatError::UnsupportedFormat(vk_format))?;
        // The descriptor must be exactly the one the writer writes, compared as bytes before
        // `ktx2::Reader` parses it: ktx2 0.5.0 panics on some malformed descriptors (a texel
        // block dimension of 255), and runtime code must not panic on a bad file.
        let (dfd, type_size) = format.dfd();
        let dfd_start = header.index.dfd_byte_offset as usize;
        let dfd_end = dfd_start.saturating_add(header.index.dfd_byte_length as usize);
        let found = bytes.get(dfd_start..dfd_end).ok_or_else(truncated)?;
        if *found != dfd_section(dfd) || header.type_size != type_size {
            return Err(TextureFormatError::DescriptorMismatch(format));
        }
        // Checks that the key/value data and every level lie inside `bytes`.
        ktx2::Reader::new(bytes).map_err(TextureFormatError::Container)?;

        // These slices are taken from `bytes` itself, so they borrow it rather than the reader.
        let kvd_start = header.index.kvd_byte_offset as usize;
        let kvd_end = kvd_start.saturating_add(header.index.kvd_byte_length as usize);
        let kvd = bytes.get(kvd_start..kvd_end).unwrap_or_default();
        let mut version = None;
        let mut swizzle = Swizzle::IDENTITY;
        let mut above = 0;
        let mut previous = None;
        for (key, value) in ktx2::KeyValueDataIterator::new(kvd) {
            if previous.is_some_and(|last| last >= key) {
                return Err(TextureFormatError::MetadataOrder);
            }
            previous = Some(key);
            // String values end with a NUL.
            let value = value.strip_suffix(&[0]).unwrap_or(value);
            match key {
                VERSION_KEY => version = Some(value),
                SWIZZLE_KEY => {
                    swizzle = Swizzle::from_ktx(value).ok_or_else(|| {
                        TextureFormatError::InvalidSwizzle(String::from_utf8_lossy(value).into_owned())
                    })?;
                }
                LEVELS_ABOVE_KEY => above = levels_above(value)?,
                _ => {}
            }
        }
        let version = version.ok_or(TextureFormatError::MissingVersion)?;
        if version != TEXTURE_VERSION.to_string().as_bytes() {
            return Err(TextureFormatError::UnsupportedVersion {
                found: String::from_utf8_lossy(version).into_owned(),
            });
        }

        let desc = TextureDesc {
            format,
            width: header.pixel_width,
            height: header.pixel_height,
            mip_level_count: header.level_count,
            swizzle,
        };
        desc.validate()?;
        let levels = (0..desc.mip_level_count as usize)
            .map(|level| {
                let at = Header::LENGTH + level * LevelIndex::LENGTH;
                let entry = bytes.get(at..at + LevelIndex::LENGTH).and_then(|entry| entry.try_into().ok());
                let entry = LevelIndex::from_bytes(
                    entry.ok_or(TextureFormatError::Container(ktx2::ParseError::UnexpectedEnd))?,
                );
                if entry.uncompressed_byte_length != entry.byte_length {
                    let level = level as u32;
                    let expected = desc.level_byte_len(level);
                    let found = if entry.byte_length == expected {
                        entry.uncompressed_byte_length
                    } else {
                        entry.byte_length
                    };
                    return Err(TextureFormatError::LevelSize { level, expected, found });
                }
                let start = usize::try_from(entry.byte_offset).unwrap_or(usize::MAX);
                let len = usize::try_from(entry.byte_length).unwrap_or(usize::MAX);
                bytes
                    .get(start..start.saturating_add(len))
                    .ok_or(TextureFormatError::Container(ktx2::ParseError::UnexpectedEnd))
            })
            .collect::<Result<_, _>>()?;
        let texture = Self { desc, levels };
        texture.validate()?;
        Ok((texture, above))
    }
}

/// A cooked texture as its file holds it: its levels from its top down, and how many of the
/// texture's levels above that are assets of their own ("Tails" in the [module docs](self)). A
/// texture that stays whole is a tail with none above.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureTail<'a> {
    pub texture: Texture<'a>,
    /// The texture's levels above [`Self::texture`]'s level 0: the whole texture's levels 0 to
    /// `above - 1`, each a [`TextureLevel`](crate::texture_level::TextureLevel).
    pub above: u32,
}

impl<'a> TextureTail<'a> {
    /// The shape of the whole texture, its levels above the tail's included.
    pub fn whole(&self) -> TextureDesc {
        let desc = self.texture.desc;
        TextureDesc {
            width: desc.width << self.above,
            height: desc.height << self.above,
            mip_level_count: desc.mip_level_count + self.above,
            ..desc
        }
    }

    /// Checks the texture, and that a cook could have split a whole one at it: the whole texture
    /// fits the size limit and its tail holds every level down to 1 × 1. The tail's top is whole
    /// blocks, as every texture's is, so it can be a top ([`can_be_top`]).
    pub fn validate(&self) -> Result<(), TextureFormatError> {
        self.texture.validate()?;
        if self.above == 0 {
            return Ok(());
        }
        let desc = self.texture.desc;
        let invalid = || TextureFormatError::InvalidLevelsAbove(self.above);
        let fits = |side: u32| u64::from(side) << self.above <= u64::from(MAX_TEXTURE_DIMENSION);
        if self.above >= full_mip_count(MAX_TEXTURE_DIMENSION, MAX_TEXTURE_DIMENSION)
            || !fits(desc.width)
            || !fits(desc.height)
        {
            return Err(invalid());
        }
        self.whole().validate()?;
        if desc.mip_level_count != full_mip_count(desc.width, desc.height) {
            return Err(invalid());
        }
        Ok(())
    }

    /// Writes the tail as a KTX2 file, as [`Texture::to_ktx2`] does, with its levels above in its
    /// key/value data. The bytes depend only on the tail.
    pub fn to_ktx2(&self) -> Result<Vec<u8>, TextureFormatError> {
        self.validate()?;
        self.texture.write_ktx2(self.above)
    }

    /// Parses and validates a cooked KTX2 file, a tail or a whole texture. The levels borrow from
    /// `bytes`, which needs no particular alignment.
    pub fn from_ktx2(bytes: &'a [u8]) -> Result<Self, TextureFormatError> {
        let (texture, above) = Texture::read_ktx2(bytes)?;
        let tail = Self { texture, above };
        tail.validate()?;
        Ok(tail)
    }
}

/// The value of a `SapphireLevelsAbove` entry, written as the writer writes it: decimal digits
/// with no leading zero, and never 0, which isn't written.
fn levels_above(value: &[u8]) -> Result<u32, TextureFormatError> {
    let invalid = || TextureFormatError::InvalidLevelsAboveText(String::from_utf8_lossy(value).into_owned());
    if value.first().is_none_or(|&first| first == b'0') || !value.iter().all(u8::is_ascii_digit) {
        return Err(invalid());
    }
    std::str::from_utf8(value).ok().and_then(|text| text.parse().ok()).ok_or_else(invalid)
}

/// The key/value data section: every entry, sorted by key as KTX2 requires, each padded to 4
/// bytes.
fn dfd_section(dfd: dfd::Basic) -> Vec<u8> {
    let block = dfd::Block::Basic(dfd).to_vec();
    // The section starts with its own total length.
    let mut section = to_u32(4 + block.len()).to_le_bytes().to_vec();
    section.extend_from_slice(&block);
    section
}

fn key_value_data(swizzle: Swizzle, above: u32) -> Vec<u8> {
    let version = TEXTURE_VERSION.to_string();
    let swizzle = swizzle.to_ktx();
    let above_text = above.to_string();
    let mut entries: Vec<(&str, &[u8])> =
        vec![(VERSION_KEY, version.as_bytes()), (WRITER_KEY, WRITER.as_bytes())];
    if swizzle != Swizzle::IDENTITY.to_ktx() {
        entries.push((SWIZZLE_KEY, &swizzle));
    }
    if above != 0 {
        entries.push((LEVELS_ABOVE_KEY, above_text.as_bytes()));
    }
    entries.sort_by_key(|&(key, _)| key.as_bytes());
    let mut out = Vec::new();
    for (key, value) in entries {
        // Key, NUL, value, NUL: every value here is a string.
        let len = key.len() + 1 + value.len() + 1;
        out.extend_from_slice(&to_u32(len).to_le_bytes());
        out.extend_from_slice(key.as_bytes());
        out.push(0);
        out.extend_from_slice(value);
        out.push(0);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

fn to_u32(len: usize) -> u32 {
    u32::try_from(len).expect("KTX2 sections of a texture within MAX_TEXTURE_DIMENSION fit in u32")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Level bytes that differ between levels and positions, so a misplaced level shows.
    fn levels_for(desc: &TextureDesc) -> Vec<Vec<u8>> {
        (0..desc.mip_level_count)
            .map(|level| {
                (0..desc.level_byte_len(level)).map(|i| (i as u8).wrapping_mul(31) ^ level as u8).collect()
            })
            .collect()
    }

    fn desc(format: TextureFormat, width: u32, height: u32) -> TextureDesc {
        TextureDesc {
            format,
            width,
            height,
            mip_level_count: full_mip_count(width, height),
            swizzle: Swizzle::IDENTITY,
        }
    }

    fn write(desc: TextureDesc) -> Vec<u8> {
        let levels = levels_for(&desc);
        Texture { desc, levels: levels.iter().map(Vec::as_slice).collect() }.to_ktx2().unwrap()
    }

    #[test]
    fn mip_counts_and_extents() {
        assert_eq!(full_mip_count(1, 1), 1);
        assert_eq!(full_mip_count(2, 1), 2);
        assert_eq!(full_mip_count(256, 16), 9);
        assert_eq!(full_mip_count(255, 3), 8);
        assert_eq!(full_mip_count(1000, 1000), 10);
        let d = desc(TextureFormat::Bc7RgbaUnorm, 20, 12);
        let extents: Vec<_> = (0..d.mip_level_count).map(|level| d.level_extent(level)).collect();
        assert_eq!(extents, [(20, 12), (10, 6), (5, 3), (2, 1), (1, 1)]);
        // Small levels of block formats still take whole blocks.
        let bytes: Vec<_> = (0..d.mip_level_count).map(|level| d.level_byte_len(level)).collect();
        assert_eq!(bytes, [15 * 16, 6 * 16, 2 * 16, 16, 16]);
        assert_eq!(TextureFormat::Astc { block: AstcBlock::B6x6, srgb: true }.image_byte_len(13, 6), 3 * 16);
        assert_eq!(TextureFormat::Rgb9e5Ufloat.image_byte_len(3, 5), 60);
    }

    #[test]
    fn every_format_round_trips_through_ktx2() {
        for format in TextureFormat::ALL {
            assert_eq!(TextureFormat::from_vk_format(format.vk_format()), Some(format));
            let (block_width, block_height) = format.block_dimensions();
            let d =
                TextureDesc { swizzle: Swizzle::IDENTITY, ..desc(format, block_width * 5, block_height * 3) };
            let levels = levels_for(&d);
            let texture = Texture { desc: d, levels: levels.iter().map(Vec::as_slice).collect() };
            let bytes = texture.to_ktx2().unwrap();
            let read = Texture::from_ktx2(&bytes).unwrap();
            assert_eq!(read, texture, "{format:?}");
            assert_eq!(texture.to_ktx2().unwrap(), bytes, "{format:?}: writing is deterministic");

            // The ktx2 crate reads the same levels, smallest first in the file, each aligned.
            let reader = ktx2::Reader::new(&bytes[..]).unwrap();
            let levels: Vec<&[u8]> = reader.levels().map(|level| level.data).collect();
            assert_eq!(levels, texture.levels, "{format:?}");
            // String values carry their NUL, which the crate leaves in.
            assert_eq!(reader.writer(), Some("sapphire_pipeline\0"));
            let offsets: Vec<usize> =
                read.levels.iter().map(|level| level.as_ptr() as usize - bytes.as_ptr() as usize).collect();
            assert!(offsets.windows(2).all(|pair| pair[0] > pair[1]), "{format:?}: {offsets:?}");
            let alignment = format.block_bytes().max(4) as usize;
            assert!(offsets.iter().all(|offset| offset % alignment == 0), "{format:?}: {offsets:?}");
        }
    }

    /// The tail's top for a base `width × height` in `format` with every level.
    fn top(format: TextureFormat, width: u32, height: u32) -> u32 {
        tail_top(&desc(format, width, height))
    }

    #[test]
    fn a_texture_splits_at_its_first_small_level_that_can_be_a_top() {
        use TextureFormat::*;
        let astc = |block| Astc { block, srgb: true };
        // Powers of two split at their first level of 128 or less on the longer side.
        assert_eq!(top(Bc7RgbaUnormSrgb, 2048, 2048), 4);
        assert_eq!(top(Bc7RgbaUnormSrgb, 1024, 256), 3);
        assert_eq!(top(Bc5RgUnorm, 256, 1024), 3);
        assert_eq!(top(astc(AstcBlock::B4x4), 128, 128), 0, "already small: it stays whole");
        assert_eq!(top(Bc7RgbaUnormSrgb, 256, 8), 1, "a top may be as small as one block");
        // Not a power of two: 1000 × 600 halves once in whole 4 × 4 blocks, so its tail is 500 × 300.
        assert_eq!(top(Bc7RgbaUnormSrgb, 1000, 600), 1);
        assert_eq!(top(Bc7RgbaUnormSrgb, 1004, 600), 0, "1004 halves to 502, not whole blocks");
        // Every ASTC block the cook allows: block × 2^k must divide both sides.
        assert_eq!(top(astc(AstcBlock::B4x4), 1024, 1024), 3);
        assert_eq!(top(astc(AstcBlock::B5x5), 640, 320), 3, "80 × 40, 5 × 2^3 divides both");
        assert_eq!(top(astc(AstcBlock::B5x5), 500, 500), 2, "125 × 125 is small, and 5 × 2^2 divides 500");
        assert_eq!(top(astc(AstcBlock::B5x5), 330, 330), 1, "5 × 2^2 doesn't divide 330, so not 82 × 82");
        assert_eq!(top(astc(AstcBlock::B6x6), 768, 384), 3);
        assert_eq!(top(astc(AstcBlock::B6x6), 1536, 1536), 4, "96 × 96: 6 × 2^4 divides 1536");
        assert_eq!(top(astc(AstcBlock::B8x8), 2048, 1024), 4);
        assert_eq!(top(astc(AstcBlock::B8x8), 1000, 1000), 0, "16 doesn't divide 1000");
        // Uncompressed levels are whole one-texel blocks, so halving exactly is the rule.
        assert_eq!(top(R16Unorm, 1024, 1024), 3);
        assert_eq!(top(Rgba8UnormSrgb, 768, 300), 2, "192 × 75: 2^3 doesn't divide 300");
        // A texture of one level never splits.
        let single = TextureDesc { mip_level_count: 1, ..desc(Bc7RgbaUnormSrgb, 2048, 2048) };
        assert_eq!(tail_top(&single), 0);
        // A level at or past the last can't be a top, nor can a step past 32 bits.
        assert!(!can_be_top(&desc(Bc7RgbaUnormSrgb, 8, 8), 4));
        assert!(!can_be_top(&desc(Bc7RgbaUnormSrgb, 8, 8), 40));
        // The tail holds every level from its top down.
        for (format, width, height) in [(Bc7RgbaUnormSrgb, 1000, 600), (astc(AstcBlock::B6x6), 768, 384)] {
            let d = desc(format, width, height);
            let top = tail_top(&d);
            let (tail_width, tail_height) = d.level_extent(top);
            assert_eq!(full_mip_count(tail_width, tail_height), d.mip_level_count - top);
        }
    }

    #[test]
    fn a_tail_names_its_levels_above_and_reads_as_a_texture() {
        let whole = desc(TextureFormat::Bc7RgbaUnormSrgb, 64, 32);
        let levels = levels_for(&whole);
        let tail_desc = TextureDesc { width: 16, height: 8, mip_level_count: 5, ..whole };
        let tail = TextureTail {
            texture: Texture { desc: tail_desc, levels: levels[2..].iter().map(Vec::as_slice).collect() },
            above: 2,
        };
        assert_eq!(tail.whole(), whole);
        let bytes = tail.to_ktx2().unwrap();
        assert_eq!(TextureTail::from_ktx2(&bytes).unwrap(), tail);
        // Any reader takes it as the 16 × 8 texture it holds.
        assert_eq!(Texture::from_ktx2(&bytes).unwrap(), tail.texture);
        let reader = ktx2::Reader::new(&bytes[..]).unwrap();
        assert!(reader.key_value_data().any(|(key, value)| key == LEVELS_ABOVE_KEY && value == b"2\0"));
        // A whole texture is a tail with none above, and writes as it always has.
        let plain = TextureTail { texture: tail.texture.clone(), above: 0 };
        assert_eq!(plain.to_ktx2().unwrap(), tail.texture.to_ktx2().unwrap());
        assert!(
            ktx2::Reader::new(&plain.to_ktx2().unwrap()[..])
                .unwrap()
                .key_value_data()
                .all(|(key, _)| key != LEVELS_ABOVE_KEY)
        );

        // What no cook writes: a tail missing its lower levels, a top that can't be one, a whole texture
        // too large, and other spellings of the count.
        let short = TextureTail {
            texture: Texture {
                desc: TextureDesc { mip_level_count: 4, ..tail_desc },
                levels: levels[2..6].iter().map(Vec::as_slice).collect(),
            },
            above: 2,
        };
        assert!(matches!(short.validate(), Err(TextureFormatError::InvalidLevelsAbove(2))));
        assert!(matches!(
            TextureTail { above: 11, ..tail.clone() }.validate(),
            Err(TextureFormatError::InvalidLevelsAbove(11))
        ));
        for text in ["02", "0", "", "-1", "+1", "two", "99999999999"] {
            assert!(levels_above(text.as_bytes()).is_err(), "{text:?}");
        }
        assert_eq!(levels_above(b"12").unwrap(), 12);
        let at =
            bytes.windows(LEVELS_ABOVE_KEY.len()).position(|w| w == LEVELS_ABOVE_KEY.as_bytes()).unwrap();
        for (value, error) in [(b'0', true), (b'x', true), (b'3', false)] {
            let mut patched = bytes.clone();
            patched[at + LEVELS_ABOVE_KEY.len() + 1] = value;
            let read = TextureTail::from_ktx2(&patched);
            if error {
                assert!(matches!(read, Err(TextureFormatError::InvalidLevelsAboveText(_))), "{read:?}");
            } else {
                // Three above a 16 × 8 tail of every level is a 128 × 64 texture, which a cook could have split.
                assert_eq!(read.unwrap().whole().width, 128);
            }
        }
    }

    #[test]
    fn swizzles_round_trip_and_apply() {
        let ra01 = Swizzle([Component::R, Component::A, Component::Zero, Component::One]);
        assert_eq!(ra01.to_string(), "ra01");
        assert_eq!(ra01.apply([0.25, 0.25, 0.25, 0.75]), [0.25, 0.75, 0.0, 1.0]);
        assert_eq!(Swizzle::IDENTITY.apply([1.0, 2.0, 3.0, 4.0]), [1.0, 2.0, 3.0, 4.0]);

        let d = TextureDesc {
            swizzle: ra01,
            ..desc(TextureFormat::Astc { block: AstcBlock::B4x4, srgb: false }, 8, 8)
        };
        let bytes = write(d);
        assert_eq!(Texture::from_ktx2(&bytes).unwrap().desc.swizzle, ra01);
        let reader = ktx2::Reader::new(&bytes[..]).unwrap();
        let keys: Vec<&str> = reader.key_value_data().map(|(key, _)| key).collect();
        assert_eq!(keys, [SWIZZLE_KEY, WRITER_KEY, VERSION_KEY], "sorted by key");
        assert!(reader.key_value_data().any(|(key, value)| key == SWIZZLE_KEY && value == b"ra01\0"));

        // Swap the first two entries, then replace the writer by a second valid swizzle.
        let start = reader.header().index.kvd_byte_offset as usize;
        let len = reader.header().index.kvd_byte_length as usize;
        let entry = |offset: usize| {
            (4 + u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize)
                .next_multiple_of(4)
        };
        let first = entry(start);
        let second = entry(start + first);
        let mut wrong = bytes.clone();
        wrong[start..start + first + second].rotate_left(first);
        assert!(matches!(Texture::from_ktx2(&wrong), Err(TextureFormatError::MetadataOrder)));
        let mut duplicate = bytes.clone();
        duplicate.copy_within(start..start + first, start + first);
        duplicate.copy_within(start + first + second..start + len, start + 2 * first);
        duplicate[60..64].copy_from_slice(&to_u32(len + first - second).to_le_bytes());
        assert!(matches!(Texture::from_ktx2(&duplicate), Err(TextureFormatError::MetadataOrder)));

        // The identity isn't written.
        let plain = write(desc(TextureFormat::Bc5RgUnorm, 8, 8));
        assert!(ktx2::Reader::new(&plain[..]).unwrap().key_value_data().all(|(key, _)| key != SWIZZLE_KEY));
    }

    #[test]
    fn reads_unaligned_input() {
        let d = desc(TextureFormat::Rgba16Float, 6, 5);
        let mut bytes = vec![0u8];
        bytes.extend(write(d));
        let texture = Texture::from_ktx2(&bytes[1..]).unwrap();
        assert_eq!(texture.desc, d);
        let levels = levels_for(&d);
        assert_eq!(texture.levels, levels.iter().map(Vec::as_slice).collect::<Vec<_>>());
    }

    #[test]
    fn rejects_textures_the_renderer_cannot_use() {
        let invalid = |d: TextureDesc| {
            let levels = levels_for(&TextureDesc { mip_level_count: d.mip_level_count.min(15), ..d });
            Texture { desc: d, levels: levels.iter().map(Vec::as_slice).collect() }.to_ktx2().unwrap_err()
        };
        let bc7 = desc(TextureFormat::Bc7RgbaUnormSrgb, 16, 8);
        assert!(matches!(
            invalid(TextureDesc { width: 18, ..bc7 }),
            TextureFormatError::NotWholeBlocks { width: 18, height: 8, .. }
        ));
        assert!(matches!(invalid(TextureDesc { width: 0, ..bc7 }), TextureFormatError::InvalidSize { .. }));
        assert!(matches!(
            invalid(TextureDesc { width: MAX_TEXTURE_DIMENSION + 4, ..bc7 }),
            TextureFormatError::InvalidSize { .. }
        ));
        assert!(matches!(
            invalid(TextureDesc { mip_level_count: 6, ..bc7 }),
            TextureFormatError::InvalidLevelCount { count: 6, max: 5 }
        ));
        assert!(matches!(
            invalid(TextureDesc { mip_level_count: 0, ..bc7 }),
            TextureFormatError::InvalidLevelCount { count: 0, max: 5 }
        ));

        let levels = levels_for(&bc7);
        let mut short: Vec<&[u8]> = levels.iter().map(Vec::as_slice).collect();
        short[1] = &short[1][1..];
        let error = Texture { desc: bc7, levels: short.clone() }.validate().unwrap_err();
        assert!(
            matches!(error, TextureFormatError::LevelSize { level: 1, expected: 32, found: 31 }),
            "{error}"
        );
        short.pop();
        let error = Texture { desc: bc7, levels: short }.validate().unwrap_err();
        assert!(matches!(error, TextureFormatError::InvalidLevelCount { count: 4, max: 5 }), "{error}");
    }

    #[test]
    fn rejects_files_it_did_not_write() {
        let bytes = write(desc(TextureFormat::Bc4RUnorm, 8, 4));
        let patched = |at: usize, value: u32| {
            let mut bytes = bytes.clone();
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            Texture::from_ktx2(&bytes).unwrap_err()
        };
        // Header fields, by offset: format 12, depth 28, layers 32, faces 36, levels 40,
        // supercompression 44.
        assert!(matches!(
            patched(12, ktx2::Format::BC1_RGB_UNORM_BLOCK.value()),
            TextureFormatError::UnsupportedFormat(_)
        ));
        assert!(matches!(
            patched(12, ktx2::Format::BC5_UNORM_BLOCK.value()),
            TextureFormatError::DescriptorMismatch(_)
        ));
        assert!(matches!(patched(28, 2), TextureFormatError::NotA2dImage));
        assert!(matches!(patched(32, 2), TextureFormatError::NotA2dImage));
        assert!(matches!(patched(36, 6), TextureFormatError::NotA2dImage));
        assert!(matches!(patched(44, 2), TextureFormatError::Supercompressed));
        assert!(matches!(patched(0, 0), TextureFormatError::Container(_)));
        assert!(matches!(Texture::from_ktx2(&bytes[..100]), Err(TextureFormatError::Container(_))));
        assert!(matches!(Texture::from_ktx2(&bytes[..40]), Err(TextureFormatError::Container(_))));

        // A texel block dimension of 255 makes ktx2 0.5.0's descriptor parser panic; the
        // reader turns it away first. The dimensions follow the DFD section's length (4 bytes),
        // the block header (8) and four one-byte fields.
        let dimensions = u32::from_le_bytes(bytes[48..52].try_into().unwrap()) as usize + 4 + 8 + 4;
        for i in 0..4 {
            let mut bad = bytes.clone();
            bad[dimensions + i] = 0xff;
            assert!(matches!(Texture::from_ktx2(&bad), Err(TextureFormatError::DescriptorMismatch(_))));
        }

        // A level index entry whose length doesn't match the format's.
        let first_entry = Header::LENGTH + 8;
        assert!(matches!(
            patched(first_entry, 15),
            TextureFormatError::LevelSize { level: 0, expected: 16, found: 15 }
        ));

        assert!(matches!(
            patched(first_entry + 8, 15),
            TextureFormatError::LevelSize { level: 0, expected: 16, found: 15 }
        ));
        assert!(matches!(patched(64, 32), TextureFormatError::Supercompressed));
        assert!(matches!(patched(72, 4), TextureFormatError::Supercompressed));

        let mut versioned = bytes.clone();
        let at = versioned.windows(VERSION_KEY.len()).position(|w| w == VERSION_KEY.as_bytes()).unwrap();
        versioned[at + VERSION_KEY.len() + 1] = b'9';
        assert!(matches!(
            Texture::from_ktx2(&versioned),
            Err(TextureFormatError::UnsupportedVersion { found }) if found == "9"
        ));
        versioned[at] = b'X';
        assert!(matches!(Texture::from_ktx2(&versioned), Err(TextureFormatError::MissingVersion)));
    }
}
