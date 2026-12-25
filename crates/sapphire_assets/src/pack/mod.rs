//! Packs (`.spack`): the files cooked content ships in (spec §5.10, M1 A4).
//!
//! A pack holds cooked assets (meshes, textures, materials) by [`AssetId`], each exactly the bytes
//! the cook wrote, compressed in 64 KB blocks so any block can be read and decoded on its own. Its
//! table of contents is the runtime's ID index: nothing at runtime names an asset by path
//! (rule R5). The few kinds a person asks for by name carry a name beside their ID ([`Toc::named`]):
//! a clip's or a move set's, never a path, which is how the dev tools find them with no list in code.
//!
//! # Layout
//!
//! Every integer is little-endian.
//!
//! | Offset | Size | Part |
//! |---|---|---|
//! | 0 | 256 | header ([`PackHeader`]) |
//! | 256 | 80 × entries | one entry per asset, sorted by ID ([`Entry`]) |
//! | … | 48 × blocks | one per block, asset by asset in entry order ([`Block`]) |
//! | … | 16 × dependencies | asset IDs, each entry's in a run of its own, sorted |
//! | … | 16 × pipeline keys | [`PipelineKey::to_row`], each mesh's in a run of its own, in slot order |
//! | … | `names_len` | names, if any asset has one: for each entry in order, its length (u16, 0 for none) and its UTF-8 bytes, then zeros up to a multiple of 16 |
//! | `data_offset` | `data_len` | block data, each block starting 16-byte aligned |
//!
//! The header:
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 4 | magic `SPAK` |
//! | 4 | 4 | format version, [`PACK_VERSION`] |
//! | 8 | 4 | header length, 256 |
//! | 12 | 4 | flags, 0 |
//! | 16 | 4 | block size, [`BLOCK_SIZE`] |
//! | 20 | 12 | entry, block and dependency counts (u32 each) |
//! | 32 | 24 | table of contents length, data offset and data length (u64 each) |
//! | 56 | 4 | pipeline key count (u32) |
//! | 60 | 4 | bytes of names (u32), a multiple of 16 |
//! | 64 | 32 | blake3 of the table of contents |
//! | 96 | 4 | this file's part of its pack, from 0 (u32) |
//! | 100 | 4 | how many parts the pack is in, 1 to [`MAX_PARTS`] (u32) |
//! | 104 | 8 | the cut's stamp: the same in every part of a pack, 0 in a pack of one part |
//! | 112 | 16 | reserved, 0 |
//! | 128 | 32 | blake3 of bytes 0..128: the header hash |
//! | 160 | 96 | signature: scheme (u32), 28 bytes for the signing key's ID, 64 signature bytes; all 0 while unsigned |
//!
//! An entry is the asset's ID (16 bytes), its [`AssetKind`] (u8) and [`Codec`] (u8), its pipeline key
//! count (u16), its first block and block count, its first dependency and dependency count and its
//! first pipeline key (u32 each), its size (u64) and the blake3 hash of its bytes (32). A block is its
//! offset in the data (u64), its stored length (u32), its [`Codec`] (u8), 3 reserved bytes and the
//! blake3 hash of its stored bytes (32). Reserved bytes are 0.
//!
//! # Integrity
//!
//! Every byte a reader uses is covered by a hash (the alignment padding between blocks is never
//! read): the header hash covers the header, which holds the table of contents' hash, which holds
//! every block's hash. [`Toc::read`] checks the header, the table of
//! contents and their consistency (counts, sizes, ranges, order, the data's extent against the
//! file's length) when a pack is mounted; each block's hash is checked before the block is
//! decoded, and each asset's hash after its blocks are. Corrupt, truncated or hostile data is an
//! error, never a panic, and a decoder only ever sees bytes whose hash matched.
//!
//! **Signing:** packs stay unsigned (M4 P1). A signed release manifest names each pack by its size and
//! header hash ([`PackHeader::hash`], [`crate::manifest`]), and through it every byte of the pack, and a
//! shipping build mounts only a pack it names. The signature fields stay reserved: a reader rejects any
//! scheme it doesn't know, and today every nonzero one. Every cooked asset is still validated when it is
//! decoded: spec §5.9's skipping bytecheck for verified packs would rest on the manifest's signature, and
//! nothing skips it yet.
//!
//! # Blocks and codecs
//!
//! An asset's bytes are cut into [`BLOCK_SIZE`] blocks (its last one shorter), each compressed on
//! its own with the asset's [`Codec`]: zstd for most data, lz4 for data that must decode fast
//! (the packer's policy, in `sapphire_pipeline::pack`). A block that compression doesn't shrink
//! by at least 1/64 is stored raw ([`Codec::None`]), so decoders skip data that doesn't compress,
//! such as already-compressed sections. Blocks start 16-byte aligned and lie in entry order, so
//! an asset stored raw is contiguous and aligned in the file: memory-mapping one in place is
//! possible later without a format change.
//!
//! # Pipeline keys
//!
//! A mesh's run says what each of its material slots draws through (M3 K1, [`PipelineKey`]), and a costume or
//! skin variant's what each slot it gives another material draws through over its base (M6 W19,
//! [`PipelineKey::of_variant`]), so a load can build a pack's pipelines before anything draws, a look worn
//! later among them, with no asset decoded. The table holds them
//! rather than the mesh because a slot may bind a material asset, whose flags can change without the
//! mesh's bytes changing. A key says too whether its material reads the reflection cube, whose prefilter is what
//! such a material's frames build beyond its own pipelines. Format 1 had no keys, and format 3's had no reflection
//! byte.
//!
//! # Parts
//!
//! A pack may be cut into parts (M6 K2), each a file of this layout holding some of its assets, with its own
//! header, table of contents and hashes: part 0 is `<name>.spack` and part `k` is `<name>.<k>.spack`
//! ([`part_name`]). A part is a pack in every other way: a release manifest names each by its file's name, a
//! patch replaces the parts whose bytes changed and keeps the rest, and the asset server mounts a pack's parts
//! together, as one table of contents, by the pack's name. Each header says which part it is and how many the
//! pack has, and the stamp of the cut that made it, so a mount finds every part from the first and refuses a
//! set whose parts disagree on their place, their count or their cut. The packer decides the cut and its stamp
//! (`sapphire_pipeline::pack`'s "Parts"); a small pack is one part, under its own name.
//!
//! **Format 5** added the part fields where format 4 had reserved bytes. **Format 6** (M6 W19) lets a costume
//! variant's run hold keys, which a format 5 reader refuses. A pack of another format is refused, saying what
//! to do ([`PackError::UnsupportedVersion`]). Nothing needs to read an older pack: an app reads only
//! what its own cook wrote, or a patch made for that cook (`sapphire_patch`), so a cook made before format 6 is
//! simply cooked again.
//!
//! [`PackReader`] reads packs held in memory (tools and tests). The runtime reads ranges through
//! the asset server's IO ([`crate::PackSource`]) and decodes them with [`Toc::decode_asset`].

mod metadata;
mod write;

use std::fmt;
use std::ops::Range;

use sapphire_serialize::cooked::AlignedVec;
use serde::{Deserialize, Serialize};

use crate::{AssetId, AssetKind, PipelineKey};

pub use metadata::{PackMetadataBudget, PackMetadataRead};
pub use write::{PACK_OVERHEAD, PackAsset, StoredBlock, write_pack, write_part};

/// Conventional file extension for packs.
pub const PACK_EXTENSION: &str = "spack";
/// The pack layout this build reads and writes. Readers reject other versions (see "Parts" above).
pub const PACK_VERSION: u32 = 6;
/// The most parts a pack's header can count. A release names at most [`crate::manifest::MAX_PACKS`] files
/// of packs, parts included, and the packer holds a cook to that, so a shipped pack has fewer.
pub const MAX_PARTS: u32 = 4096;
/// Bytes per block of an asset (its last block may be shorter).
pub const BLOCK_SIZE: usize = 64 * 1024;
/// Bytes in a pack's header.
pub const HEADER_LEN: usize = 256;
/// The largest asset a pack may hold, decoded: 1 GiB. The largest texture the engine cooks, 16384² BC7
/// with its mips, is a third of that. A pack can't make a reader allocate more for one asset,
/// however it is crafted, until signatures (M4) vouch for packs.
pub const MAX_ASSET_SIZE: u64 = 1 << 30;

const MAGIC: [u8; 4] = *b"SPAK";
/// The header bytes the header hash covers: everything before it.
const HASHED_HEADER_LEN: usize = 128;
const ENTRY_LEN: usize = 80;
const BLOCK_LEN: usize = 48;
const DEPENDENCY_LEN: usize = 16;
const PIPELINE_KEY_LEN: usize = PipelineKey::ROW_LEN;
/// The names' section is padded to a multiple of this, so the data after it starts aligned.
const NAMES_ALIGN: usize = 16;
/// Block data starts at multiples of this, as rkyv archives and KTX2 levels need.
const DATA_ALIGN: u64 = 16;

/// The file a pack named `name` is stored in: `<name>.spack`.
pub fn file_name(name: &str) -> String {
    format!("{name}.{PACK_EXTENSION}")
}

/// The name part `part` of pack `pack` is stored and released under: the pack's own for part 0, and
/// `<pack>.<part>` for the others (see "Parts" above).
pub fn part_name(pack: &str, part: u32) -> String {
    if part == 0 { pack.to_owned() } else { format!("{pack}.{part}") }
}

/// The pack a file named `name` (without `.spack`) belongs to, and which part of it the name says it is:
/// [`part_name`]'s inverse. A name without a part number is part 0 of the pack of that name.
pub fn pack_of_part(name: &str) -> (&str, u32) {
    let part = name.rsplit_once('.').and_then(|(pack, part)| {
        let number = !part.starts_with('0') && part.bytes().all(|byte| byte.is_ascii_digit());
        part.parse().ok().filter(|_| number).map(|part| (pack, part))
    });
    part.unwrap_or((name, 0))
}

/// How a block's bytes are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Codec {
    /// As they are.
    None = 0,
    /// LZ4 block format (`lz4_flex`): for data that must decode fast.
    Lz4 = 1,
    /// A zstd frame without checksum (blocks have blake3 hashes): for most data.
    Zstd = 2,
}

impl Codec {
    /// The codec a pack stores as `value`, if any.
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::None),
            1 => Some(Self::Lz4),
            2 => Some(Self::Zstd),
            _ => None,
        }
    }

    /// The name used in messages.
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Lz4 => "lz4",
            Self::Zstd => "zstd",
        }
    }
}

impl fmt::Display for Codec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A pack that can't be read, or an asset in it that can't be decoded.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PackError {
    #[error("not a pack (no `SPAK` magic)")]
    NotAPack,
    #[error("{}", unsupported_version(*.0))]
    UnsupportedVersion(u32),
    #[error(
        "the file is part {part} of {parts} of its pack, where part {expected} of {expected_parts} belongs: its \
         parts come from different cooks, or a part was asked for by its own name; cook again, and mount a pack \
         by its pack's name"
    )]
    Part { part: u32, parts: u32, expected: u32, expected_parts: u32 },
    #[error(
        "part {part} was cut otherwise than its pack's part 0: its parts come from different cooks; cook again"
    )]
    OtherCut { part: u32 },
    #[error("part {part} of {parts} isn't one of 1 to {MAX_PARTS} parts")]
    PartRange { part: u32, parts: u32 },
    #[error("the pack can't be cut into at most {MAX_PARTS} parts of {cap} bytes")]
    Uncuttable { cap: u64 },
    #[error("the pack's header doesn't match its hash: the file is corrupt")]
    HeaderHash,
    #[error("the pack's header is inconsistent: {0}")]
    Header(&'static str),
    #[error("signature scheme {0} is not supported (packs are unsigned until M4)")]
    UnsupportedSignature(u32),
    #[error("the pack is truncated: {found} bytes, but its header describes {expected}")]
    Truncated { expected: u64, found: u64 },
    #[error("pack metadata needs {additional} bytes with {reserved} of {limit} bytes already reserved")]
    MetadataBudget { additional: u64, reserved: u64, limit: u64 },
    #[error("the pack's table of contents doesn't match its hash: the file is corrupt")]
    TocHash,
    #[error("the pack's table of contents is inconsistent at {part} {index}: {reason}")]
    Toc { part: &'static str, index: usize, reason: &'static str },
    #[error("block {block} of asset {id} doesn't match its hash: the file is corrupt")]
    BlockHash { id: AssetId, block: u32 },
    #[error("block {block} of asset {id} doesn't decode with {codec}: {reason}")]
    Decode { id: AssetId, block: u32, codec: Codec, reason: String },
    #[error("asset {id} decoded to bytes that don't match its hash")]
    AssetHash { id: AssetId },
    #[error("the pack has no asset {0}")]
    Missing(AssetId),
    #[error("asset {0} is in the pack twice")]
    Duplicate(AssetId),
    #[error("asset {id} can't be packed: {reason}")]
    Invalid { id: AssetId, reason: &'static str },
    #[error("asset {id} failed to compress with {codec}: {reason}")]
    Encode { id: AssetId, codec: Codec, reason: String },
}

/// What a pack of format `found` takes to be read, said to whoever has it.
fn unsupported_version(found: u32) -> String {
    if found < PACK_VERSION {
        format!(
            "pack format {found} is older than this build's {PACK_VERSION}: cook the content again (`cargo xtask \
             content`)"
        )
    } else {
        format!(
            "pack format {found} is newer than this build's {PACK_VERSION}: read it with the build that cooked it"
        )
    }
}

/// A pack's header, checked ([`Self::read`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackHeader {
    pub entry_count: u32,
    pub block_count: u32,
    pub dependency_count: u32,
    pub pipeline_key_count: u32,
    /// Bytes of names, padding included: 0 where no asset has one.
    pub names_len: u32,
    /// This file's part of its pack, from 0 (see "Parts" in the [module docs](self)).
    pub part: u32,
    /// How many parts the pack is in.
    pub parts: u32,
    /// The stamp of the cut that made the part: the same in every part of a pack, zeros in a pack of one part.
    pub cut: [u8; 8],
    /// Where block data starts in the file: right after the table of contents.
    pub data_offset: u64,
    pub data_len: u64,
    pub toc_hash: [u8; 32],
}

impl PackHeader {
    /// Checks and reads the header at the start of `bytes` (which may hold more of the file).
    pub fn read(bytes: &[u8]) -> Result<Self, PackError> {
        let Some(header) = bytes.first_chunk::<HEADER_LEN>() else {
            return Err(PackError::Truncated { expected: HEADER_LEN as u64, found: bytes.len() as u64 });
        };
        if header[0..4] != MAGIC {
            return Err(PackError::NotAPack);
        }
        let version = u32_at(header, 4);
        if version != PACK_VERSION {
            return Err(PackError::UnsupportedVersion(version));
        }
        let hash = blake3::hash(&header[..HASHED_HEADER_LEN]);
        if hash.as_bytes()[..] != header[HASHED_HEADER_LEN..HASHED_HEADER_LEN + 32] {
            return Err(PackError::HeaderHash);
        }
        let scheme = u32_at(header, 160);
        if scheme != 0 {
            return Err(PackError::UnsupportedSignature(scheme));
        }
        if header[164..].iter().any(|&byte| byte != 0) {
            return Err(PackError::Header("an unsigned pack has signature bytes"));
        }
        if u32_at(header, 8) as usize != HEADER_LEN {
            return Err(PackError::Header("the header length isn't 256"));
        }
        if u32_at(header, 12) != 0 {
            return Err(PackError::Header("unknown flags"));
        }
        if u32_at(header, 16) as usize != BLOCK_SIZE {
            return Err(PackError::Header("the block size isn't 64 KiB"));
        }
        if header[112..128].iter().any(|&byte| byte != 0) {
            return Err(PackError::Header("reserved bytes aren't zero"));
        }
        let (part, parts) = (u32_at(header, 96), u32_at(header, 100));
        if parts == 0 || parts > MAX_PARTS || part >= parts {
            return Err(PackError::Header("the part isn't one of 1 to 4096 parts"));
        }
        if parts == 1 && header[104..112].iter().any(|&byte| byte != 0) {
            return Err(PackError::Header("a pack of one part has a cut's stamp"));
        }
        if !(u32_at(header, 60) as usize).is_multiple_of(NAMES_ALIGN) {
            return Err(PackError::Header("the names' length isn't a multiple of 16"));
        }
        let parsed = Self {
            entry_count: u32_at(header, 20),
            block_count: u32_at(header, 24),
            dependency_count: u32_at(header, 28),
            pipeline_key_count: u32_at(header, 56),
            names_len: u32_at(header, 60),
            part,
            parts,
            cut: *header[104..112].first_chunk().expect("8 bytes"),
            data_offset: u64_at(header, 40),
            data_len: u64_at(header, 48),
            toc_hash: *header[64..96].first_chunk().expect("32 bytes"),
        };
        if u64_at(header, 32) != parsed.toc_len() {
            return Err(PackError::Header("the table of contents' length doesn't match its counts"));
        }
        if parsed.data_offset != HEADER_LEN as u64 + parsed.toc_len() {
            return Err(PackError::Header("the data doesn't follow the table of contents"));
        }
        if parsed.data_offset.checked_add(parsed.data_len).is_none() {
            return Err(PackError::Header("the data's extent overflows"));
        }
        Ok(parsed)
    }

    /// The header hash: blake3 of the header's first 128 bytes, which a release manifest names a pack by
    /// ([`crate::manifest`]). It covers the table of contents' hash, which covers every block's, so it pins
    /// every byte a reader uses. Every header byte is a field here or fixed, so this is the hash [`Self::read`]
    /// checked.
    pub fn hash(&self) -> [u8; 32] {
        *blake3::hash(&self.to_bytes()[..HASHED_HEADER_LEN]).as_bytes()
    }

    /// Bytes in the table of contents, from its counts.
    pub fn toc_len(&self) -> u64 {
        u64::from(self.entry_count) * ENTRY_LEN as u64
            + u64::from(self.block_count) * BLOCK_LEN as u64
            + u64::from(self.dependency_count) * DEPENDENCY_LEN as u64
            + u64::from(self.pipeline_key_count) * PIPELINE_KEY_LEN as u64
            + u64::from(self.names_len)
    }

    /// Where the table of contents lies in the file.
    pub fn toc_range(&self) -> Range<u64> {
        HEADER_LEN as u64..self.data_offset
    }

    /// The length of the whole file.
    pub fn file_len(&self) -> u64 {
        self.data_offset + self.data_len
    }

    /// Checks the opened file's extent before a reader requests the table of contents.
    pub(crate) fn check_file_len(&self, file_len: u64) -> Result<(), PackError> {
        let expected = self
            .data_offset
            .checked_add(self.data_len)
            .ok_or(PackError::Header("the data's extent overflows"))?;
        if file_len < expected {
            Err(PackError::Truncated { expected, found: file_len })
        } else if file_len > expected {
            Err(PackError::Header("the file is longer than the pack it holds"))
        } else {
            Ok(())
        }
    }

    /// The header's bytes, with its hash, unsigned.
    fn to_bytes(self) -> [u8; HEADER_LEN] {
        let mut header = [0; HEADER_LEN];
        header[0..4].copy_from_slice(&MAGIC);
        header[4..8].copy_from_slice(&PACK_VERSION.to_le_bytes());
        header[8..12].copy_from_slice(&(HEADER_LEN as u32).to_le_bytes());
        header[16..20].copy_from_slice(&(BLOCK_SIZE as u32).to_le_bytes());
        header[20..24].copy_from_slice(&self.entry_count.to_le_bytes());
        header[24..28].copy_from_slice(&self.block_count.to_le_bytes());
        header[28..32].copy_from_slice(&self.dependency_count.to_le_bytes());
        header[32..40].copy_from_slice(&self.toc_len().to_le_bytes());
        header[40..48].copy_from_slice(&self.data_offset.to_le_bytes());
        header[48..56].copy_from_slice(&self.data_len.to_le_bytes());
        header[56..60].copy_from_slice(&self.pipeline_key_count.to_le_bytes());
        header[60..64].copy_from_slice(&self.names_len.to_le_bytes());
        header[64..96].copy_from_slice(&self.toc_hash);
        header[96..100].copy_from_slice(&self.part.to_le_bytes());
        header[100..104].copy_from_slice(&self.parts.to_le_bytes());
        header[104..112].copy_from_slice(&self.cut);
        let hash = blake3::hash(&header[..HASHED_HEADER_LEN]);
        header[HASHED_HEADER_LEN..HASHED_HEADER_LEN + 32].copy_from_slice(hash.as_bytes());
        header
    }
}

/// One asset in a pack's table of contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: AssetId,
    pub kind: AssetKind,
    /// The codec its blocks are compressed with; each block may also be stored raw.
    pub codec: Codec,
    /// Bytes in the asset, decoded.
    pub size: u64,
    /// blake3 of the decoded asset.
    pub hash: [u8; 32],
    // Distinguish otherwise identical rows whose ranges lead into different tables.
    // This guards against accidental table mixups, not corruption (checked by Toc::read).
    table: [u8; 8],
    first_block: u32,
    first_dependency: u32,
    pipeline_keys: (u32, u16),
}

impl Entry {
    /// How many blocks the asset is cut into.
    pub fn block_count(&self) -> u32 {
        self.size.div_ceil(BLOCK_SIZE as u64) as u32
    }
}

/// One block of an asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    /// Where its stored bytes start in the file.
    pub offset: u64,
    /// Bytes stored.
    pub stored_len: u32,
    /// Bytes once decoded: [`BLOCK_SIZE`], or less for an asset's last block.
    pub len: u32,
    pub codec: Codec,
    /// blake3 of the stored bytes.
    pub hash: [u8; 32],
}

impl Block {
    /// Where its stored bytes lie in the file.
    pub fn range(&self) -> Range<u64> {
        self.offset..self.offset + u64::from(self.stored_len)
    }
}

/// A pack's checked table of contents: the runtime's index from [`AssetId`] to where an asset's
/// blocks lie and how to decode them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toc {
    header: PackHeader,
    entries: Vec<Entry>,
    blocks: Vec<Block>,
    dependencies: Vec<AssetId>,
    pipeline_keys: Vec<PipelineKey>,
    /// The assets with names, by their index in `entries`, in that order.
    names: Vec<(u32, Box<str>)>,
}

impl Toc {
    /// Checks `toc`, the bytes [`PackHeader::toc_range`] names, against `header`, and the pack's
    /// extent against `file_len`, the length of the whole file (see the module docs).
    pub fn read(header: PackHeader, toc: &[u8], file_len: u64) -> Result<Self, PackError> {
        header.check_file_len(file_len)?;
        if toc.len() as u64 != header.toc_len() {
            return Err(PackError::Truncated { expected: header.toc_len(), found: toc.len() as u64 });
        }
        if blake3::hash(toc).as_bytes() != &header.toc_hash {
            return Err(PackError::TocHash);
        }
        let entry_bytes = header.entry_count as usize * ENTRY_LEN;
        let block_bytes = header.block_count as usize * BLOCK_LEN;
        let (entry_table, rest) = toc.split_at(entry_bytes);
        let (block_table, rest) = rest.split_at(block_bytes);
        let (dependency_table, key_table) = rest.split_at(header.dependency_count as usize * DEPENDENCY_LEN);
        let (key_table, name_table) =
            key_table.split_at(header.pipeline_key_count as usize * PIPELINE_KEY_LEN);

        let mut dependencies = Vec::with_capacity(header.dependency_count as usize);
        for id in dependency_table.as_chunks::<DEPENDENCY_LEN>().0 {
            dependencies.push(AssetId::from_bytes(*id));
        }
        let toc_error =
            |part: &'static str, index: usize, reason: &'static str| PackError::Toc { part, index, reason };
        let mut pipeline_keys = Vec::with_capacity(header.pipeline_key_count as usize);
        for (index, row) in key_table.as_chunks::<PIPELINE_KEY_LEN>().0.iter().enumerate() {
            pipeline_keys
                .push(PipelineKey::from_row(row).map_err(|reason| toc_error("pipeline key", index, reason))?);
        }

        let mut entries = Vec::with_capacity(header.entry_count as usize);
        let (mut next_block, mut next_dependency, mut next_key) = (0u32, 0u32, 0u32);
        for (index, raw) in entry_table.as_chunks::<ENTRY_LEN>().0.iter().enumerate() {
            let fail = |reason| toc_error("entry", index, reason);
            let id = AssetId::from_bytes(*raw.first_chunk().expect("16 bytes"));
            let kind = AssetKind::from_u8(raw[16]).ok_or_else(|| fail("unknown asset kind"))?;
            let codec = Codec::from_u8(raw[17]).ok_or_else(|| fail("unknown codec"))?;
            let blocks = (u32_at(raw, 20), u32_at(raw, 24));
            let dependency_run = (u32_at(raw, 28), u32_at(raw, 32));
            let key_run = (u32_at(raw, 36), u16::from_le_bytes([raw[18], raw[19]]));
            let size = u64_at(raw, 40);
            if entries.last().is_some_and(|previous: &Entry| previous.id >= id) {
                return Err(fail("entries aren't sorted by ID, or an ID repeats"));
            }
            if size == 0 || size > MAX_ASSET_SIZE {
                return Err(fail("an asset is empty or larger than 1 GiB"));
            }
            if u64::from(blocks.1) != size.div_ceil(BLOCK_SIZE as u64) {
                return Err(fail("the block count doesn't match the size"));
            }
            if blocks.0 != next_block || dependency_run.0 != next_dependency {
                return Err(fail("blocks or dependencies aren't in entry order"));
            }
            if key_run.0 != next_key {
                return Err(fail("pipeline keys aren't in entry order"));
            }
            if key_run.1 > 0 && !kind.has_pipeline_keys() {
                return Err(fail("only a mesh or a variant has pipeline keys"));
            }
            next_key =
                next_key.checked_add(key_run.1.into()).ok_or_else(|| fail("too many pipeline keys"))?;
            if next_key > header.pipeline_key_count {
                return Err(fail("pipeline keys run past the table"));
            }
            next_block = next_block.checked_add(blocks.1).ok_or_else(|| fail("too many blocks"))?;
            next_dependency =
                next_dependency.checked_add(dependency_run.1).ok_or_else(|| fail("too many dependencies"))?;
            if next_block > header.block_count || next_dependency > header.dependency_count {
                return Err(fail("blocks or dependencies run past the table"));
            }
            let own = &dependencies[dependency_run.0 as usize..next_dependency as usize];
            if own.windows(2).any(|pair| pair[0] >= pair[1]) || own.contains(&id) {
                return Err(fail("dependencies aren't sorted and distinct, or include the asset itself"));
            }
            let hash = *raw[48..80].first_chunk().expect("32 bytes");
            entries.push(Entry {
                id,
                kind,
                codec,
                size,
                hash,
                table: *header.toc_hash.first_chunk().expect("8 bytes"),
                first_block: blocks.0,
                first_dependency: dependency_run.0,
                pipeline_keys: key_run,
            });
        }
        if next_block != header.block_count
            || next_dependency != header.dependency_count
            || next_key != header.pipeline_key_count
        {
            return Err(toc_error("entry", entries.len(), "blocks, dependencies or keys belong to no entry"));
        }

        let block_table = block_table.as_chunks::<BLOCK_LEN>().0;
        let mut blocks = Vec::with_capacity(header.block_count as usize);
        let mut data_end = 0u64;
        for entry in &entries {
            for block in 0..entry.block_count() {
                let index = blocks.len();
                let fail = |reason| toc_error("block", index, reason);
                // Every entry's blocks are within the table: checked with the entries.
                let raw = &block_table[index];
                let offset = u64_at(raw, 0);
                let stored_len = u32_at(raw, 8);
                let codec = Codec::from_u8(raw[12]).ok_or_else(|| fail("unknown codec"))?;
                if raw[13..16] != [0; 3] {
                    return Err(fail("reserved bytes aren't zero"));
                }
                let len = block_len(entry.size, block);
                let stored_fits = match codec {
                    Codec::None => stored_len == len,
                    _ if codec == entry.codec => stored_len > 0 && stored_len < len,
                    _ => return Err(fail("a block's codec is neither its asset's nor none")),
                };
                if !stored_fits {
                    return Err(fail("the stored length doesn't fit the codec"));
                }
                if offset != data_end.next_multiple_of(DATA_ALIGN) {
                    return Err(fail("blocks aren't laid out in order, 16-byte aligned"));
                }
                data_end = offset + u64::from(stored_len);
                if data_end > header.data_len {
                    return Err(fail("a block lies past the data"));
                }
                let hash = *raw[16..48].first_chunk().expect("32 bytes");
                blocks.push(Block { offset: header.data_offset + offset, stored_len, len, codec, hash });
            }
        }
        if data_end != header.data_len {
            return Err(PackError::Header("the data is longer than its blocks"));
        }
        let names = read_names(name_table, header.entry_count)?;
        Ok(Self { header, entries, blocks, dependencies, pipeline_keys, names })
    }

    pub fn header(&self) -> &PackHeader {
        &self.header
    }

    /// Every asset, sorted by ID.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The asset `id`, if the pack has it.
    pub fn find(&self, id: AssetId) -> Option<&Entry> {
        self.entries.binary_search_by(|entry| entry.id.cmp(&id)).ok().map(|index| &self.entries[index])
    }

    /// Every asset with a name, in ID order, and its name.
    pub fn named(&self) -> impl Iterator<Item = (&Entry, &str)> {
        self.names.iter().map(|(index, name)| (&self.entries[*index as usize], &**name))
    }

    /// The row of a local entry, including an unmodified copy. Entries borrowed directly
    /// from this table need no lookup.
    pub fn entry_index(&self, entry: &Entry) -> Option<usize> {
        self.entries.element_offset(entry).or_else(|| {
            let index = self.entries.binary_search_by_key(&entry.id, |row| row.id).ok()?;
            (self.entries[index] == *entry).then_some(index)
        })
    }

    /// An asset's blocks, in order. Panics for a foreign entry (see [`Self::entry_index`]).
    pub fn blocks(&self, entry: &Entry) -> &[Block] {
        self.entry_index(entry).expect("entry from this table");
        let first = entry.first_block;
        &self.blocks[first as usize..(first + entry.block_count()) as usize]
    }

    /// The assets an asset references, which load before it: sorted, distinct, and possibly in
    /// other packs. Panics for a foreign entry (see [`Self::entry_index`]).
    pub fn dependencies(&self, entry: &Entry) -> &[AssetId] {
        let index = self.entry_index(entry).expect("entry from this table");
        // The reader checks that the runs are contiguous in entry order.
        let end = self
            .entries
            .get(index + 1)
            .map_or(self.dependencies.len(), |next| next.first_dependency as usize);
        &self.dependencies[entry.first_dependency as usize..end]
    }

    /// What a mesh's material slots draw through, in slot order; nothing for any other asset.
    /// Panics for a foreign entry (see [`Self::entry_index`]).
    pub fn pipeline_keys_of(&self, entry: &Entry) -> &[PipelineKey] {
        self.entry_index(entry).expect("entry from this table");
        let (first, count) = entry.pipeline_keys;
        &self.pipeline_keys[first as usize..first as usize + usize::from(count)]
    }

    /// What every mesh in the pack draws through, mesh by mesh, with repeats.
    pub fn pipeline_keys(&self) -> &[PipelineKey] {
        &self.pipeline_keys
    }

    /// Where an asset's blocks lie in the file, padding between them included: one read.
    /// Panics for a foreign entry (see [`Self::entry_index`]).
    pub fn stored_range(&self, entry: &Entry) -> Range<u64> {
        let blocks = self.blocks(entry);
        let start = blocks.first().map_or(0, |block| block.offset);
        start..blocks.last().map_or(start, |block| block.range().end)
    }

    /// Decodes asset `entry` from `stored`, the bytes of its [`Self::stored_range`]: checks each
    /// block's hash, decodes it, then checks the asset's hash. The result is 16-byte aligned, as
    /// cooked meshes and materials are read.
    pub fn decode_asset(
        &self,
        entry: &Entry,
        stored: &[u8],
        decoder: &mut Decoder,
    ) -> Result<AlignedVec, PackError> {
        profiling::scope!("pack::decode_asset");
        sapphire_core::frame_loads::count(sapphire_core::frame_loads::LoadWork::Decode);
        let index = self
            .entry_index(entry)
            .ok_or(PackError::Invalid { id: entry.id, reason: "entry does not belong to this table" })?;
        let entry = &self.entries[index];
        let range = self.stored_range(entry);
        if stored.len() as u64 != range.end - range.start {
            return Err(PackError::Truncated {
                expected: range.end - range.start,
                found: stored.len() as u64,
            });
        }
        let size = usize::try_from(entry.size).map_err(|_| PackError::Invalid {
            id: entry.id,
            reason: "too large for this platform's address space",
        })?;
        let mut out = AlignedVec::with_capacity(size);
        out.resize(size, 0);
        for (index, (block, chunk)) in self.blocks(entry).iter().zip(out.chunks_mut(BLOCK_SIZE)).enumerate() {
            let start = (block.offset - range.start) as usize;
            let bytes = &stored[start..start + block.stored_len as usize];
            decoder.decode(entry.id, index as u32, block, bytes, chunk)?;
        }
        if blake3::hash(&out).as_bytes() != &entry.hash {
            return Err(PackError::AssetHash { id: entry.id });
        }
        Ok(out)
    }
}

/// Decodes blocks, keeping a zstd context between them: one per decode job, made on its first
/// zstd block.
#[derive(Default)]
pub struct Decoder {
    zstd: Option<zstd::bulk::Decompressor<'static>>,
}

impl fmt::Debug for Decoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decoder").field("zstd", &self.zstd.is_some()).finish()
    }
}

impl Decoder {
    /// Checks block `index` of asset `id` against its hash and decodes it into `out`, which must
    /// be [`Block::len`] bytes.
    pub fn decode(
        &mut self,
        id: AssetId,
        index: u32,
        block: &Block,
        stored: &[u8],
        out: &mut [u8],
    ) -> Result<(), PackError> {
        if stored.len() != block.stored_len as usize || blake3::hash(stored).as_bytes() != &block.hash {
            return Err(PackError::BlockHash { id, block: index });
        }
        let decode_error =
            |reason: String| PackError::Decode { id, block: index, codec: block.codec, reason };
        if out.len() != block.len as usize {
            return Err(decode_error(format!(
                "{} bytes of output for a {}-byte block",
                out.len(),
                block.len
            )));
        }
        let written = match block.codec {
            Codec::None if stored.len() == out.len() => {
                out.copy_from_slice(stored);
                out.len()
            }
            Codec::None => stored.len(),
            Codec::Lz4 => {
                lz4_flex::block::decompress_into(stored, out).map_err(|e| decode_error(e.to_string()))?
            }
            Codec::Zstd => {
                let zstd = match &mut self.zstd {
                    Some(zstd) => zstd,
                    slot => slot.insert(new_zstd_decoder().map_err(|e| decode_error(e.to_string()))?),
                };
                zstd.decompress_to_buffer(stored, out).map_err(|e| decode_error(e.to_string()))?
            }
        };
        if written != out.len() {
            return Err(decode_error(format!("decoded {written} bytes, expected {}", out.len())));
        }
        Ok(())
    }
}

/// A zstd decoder whose window can't exceed a block's, so a frame claiming more fails rather than
/// allocating.
fn new_zstd_decoder() -> std::io::Result<zstd::bulk::Decompressor<'static>> {
    let mut decoder = zstd::bulk::Decompressor::new()?;
    // 2^17 bytes: a 64 KiB block plus the frame format's rounding.
    decoder.set_parameter(zstd::zstd_safe::DParameter::WindowLogMax(17))?;
    Ok(decoder)
}

/// A whole pack held in memory: tools, tests and packs embedded in a binary.
#[derive(Debug)]
pub struct PackReader<'a> {
    bytes: &'a [u8],
    toc: Toc,
}

impl<'a> PackReader<'a> {
    /// Checks the header and table of contents of the pack in `bytes`.
    pub fn new(bytes: &'a [u8]) -> Result<Self, PackError> {
        let header = PackHeader::read(bytes)?;
        let toc_range = header.toc_range();
        header.check_file_len(bytes.len() as u64)?;
        let toc =
            Toc::read(header, &bytes[toc_range.start as usize..toc_range.end as usize], bytes.len() as u64)?;
        Ok(Self { bytes, toc })
    }

    pub fn toc(&self) -> &Toc {
        &self.toc
    }

    /// Checks every block against its hash, without decoding: every byte of the data a reader uses.
    pub fn check_blocks(&self) -> Result<(), PackError> {
        for entry in self.toc.entries() {
            for (index, block) in (0..).zip(self.toc.blocks(entry)) {
                let range = block.range();
                let stored = &self.bytes[range.start as usize..range.end as usize];
                if blake3::hash(stored).as_bytes() != &block.hash {
                    return Err(PackError::BlockHash { id: entry.id, block: index });
                }
            }
        }
        Ok(())
    }

    /// Decodes asset `id` whole.
    pub fn read(&self, id: AssetId) -> Result<AlignedVec, PackError> {
        let entry = self.toc.find(id).ok_or(PackError::Missing(id))?;
        let range = self.toc.stored_range(entry);
        self.toc.decode_asset(
            entry,
            &self.bytes[range.start as usize..range.end as usize],
            &mut Decoder::default(),
        )
    }

    /// Decodes block `index` of asset `id` alone: blocks are independent, so any one can be read
    /// without the others.
    pub fn read_block(&self, id: AssetId, index: u32) -> Result<Vec<u8>, PackError> {
        let entry = self.toc.find(id).ok_or(PackError::Missing(id))?;
        let block = self
            .toc
            .blocks(entry)
            .get(index as usize)
            .ok_or(PackError::Invalid { id, reason: "no block with that index" })?;
        let range = block.range();
        let mut out = vec![0; block.len as usize];
        Decoder::default().decode(
            id,
            index,
            block,
            &self.bytes[range.start as usize..range.end as usize],
            &mut out,
        )?;
        Ok(out)
    }
}

/// Decoded bytes in block `index` of an asset of `size` bytes.
fn block_len(size: u64, index: u32) -> u32 {
    let start = u64::from(index) * BLOCK_SIZE as u64;
    (size - start).min(BLOCK_SIZE as u64) as u32
}

/// Reads the names' section of a pack of `entries` assets. Nothing's asked of a name but to be text: what
/// asks for one says what it expected.
fn read_names(table: &[u8], entries: u32) -> Result<Vec<(u32, Box<str>)>, PackError> {
    if table.is_empty() {
        return Ok(Vec::new());
    }
    let mut names = Vec::with_capacity(entries as usize);
    let fail = |index: u32, reason| PackError::Toc { part: "name", index: index as usize, reason };
    let mut rest = table;
    for index in 0..entries {
        let Some((len, after)) = rest.split_first_chunk::<2>() else {
            return Err(fail(index, "names run past their section"));
        };
        let Some((name, after)) = after.split_at_checked(u16::from_le_bytes(*len) as usize) else {
            return Err(fail(index, "names run past their section"));
        };
        rest = after;
        if !name.is_empty() {
            let name = std::str::from_utf8(name).map_err(|_| fail(index, "a name isn't UTF-8"))?;
            names.push((index, name.into()));
        }
    }
    if rest.len() >= NAMES_ALIGN || rest.iter().any(|&byte| byte != 0) {
        return Err(fail(entries, "bytes follow the last name that aren't its padding"));
    }
    Ok(names)
}

fn u32_at<const N: usize>(bytes: &[u8; N], offset: usize) -> u32 {
    u32::from_le_bytes(*bytes[offset..].first_chunk().expect("inside the record"))
}

fn u64_at<const N: usize>(bytes: &[u8; N], offset: usize) -> u64 {
    u64::from_le_bytes(*bytes[offset..].first_chunk().expect("inside the record"))
}

#[cfg(test)]
mod tests;
