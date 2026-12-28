//! Writing packs. The packer (`sapphire_pipeline::pack`) encodes each asset once
//! ([`PackAsset::encode`]), caches the result, and lays packs out from encoded assets
//! ([`write_pack`]). The writer lives here, next to the reader, so one module owns the format.

use serde::{Deserialize, Serialize};

use super::{
    BLOCK_LEN, BLOCK_SIZE, Codec, DATA_ALIGN, DEPENDENCY_LEN, ENTRY_LEN, HEADER_LEN, MAX_ASSET_SIZE,
    MAX_PARTS, NAMES_ALIGN, PIPELINE_KEY_LEN, PackError, PackHeader, block_len,
};
use crate::{AssetId, AssetKind, PipelineKey};

/// What a pack's file holds besides its assets' [`PackAsset::packed_len`], at most: its header and its names'
/// padding.
pub const PACK_OVERHEAD: u64 = (HEADER_LEN + NAMES_ALIGN) as u64;

/// An asset encoded for a pack: its blocks as stored, and what its table of contents entry
/// records. Pack layouts are built from these, so an asset is compressed once however many
/// packs and pack builds it goes into.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackAsset {
    pub id: AssetId,
    pub kind: AssetKind,
    pub codec: Codec,
    /// The assets it references: sorted, distinct, and never itself.
    pub dependencies: Vec<AssetId>,
    /// Bytes in the asset, decoded.
    pub size: u64,
    /// blake3 of the decoded asset.
    pub hash: [u8; 32],
    /// One per [`BLOCK_SIZE`] of the asset, in order.
    pub blocks: Vec<StoredBlock>,
    /// What a mesh's material slots draw through, in slot order. [`Self::encode`] leaves it empty and a
    /// cached encoding doesn't hold it: a mesh's bytes don't say, for a slot that binds a material asset,
    /// so the packer fills it in for each pack it lays out.
    #[serde(skip)]
    pub pipeline_keys: Vec<PipelineKey>,
    /// What a person asks for it by, if its kind is found that way. Not part of its encoding, which assets
    /// with the same bytes share: the packer says it, for this asset in this pack.
    #[serde(skip)]
    pub name: Option<String>,
}

/// One block of a [`PackAsset`], as stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredBlock {
    /// The asset's codec, or [`Codec::None`] where compressing didn't pay.
    pub codec: Codec,
    /// blake3 of [`Self::bytes`].
    pub hash: [u8; 32],
    /// Payload in the stored codec.
    #[serde(with = "block_bytes")]
    pub bytes: Vec<u8>,
}

/// Postcard stores a byte string exactly as a sequence of u8, but can copy the entire block in one go.
/// Keep the sequence representation in text formats, where byte strings have a different spelling.
mod block_bytes {
    use sapphire_serialize::whole_bytes;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            bytes.serialize(serializer)
        } else {
            whole_bytes::serialize(bytes, serializer)
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        if deserializer.is_human_readable() {
            Vec::deserialize(deserializer)
        } else {
            whole_bytes::deserialize(deserializer)
        }
    }
}

#[test]
fn cached_blocks_match_the_original_byte_sequence_encoding() {
    use sapphire_serialize::{postcard, ron};

    let block = StoredBlock { codec: Codec::None, hash: [0; 32], bytes: vec![1, 2, 3] };
    let text = ron::to_string(&block).unwrap();
    assert!(text.contains("bytes:[1,2,3]"));
    assert_eq!(ron::from_str::<StoredBlock>(&text).unwrap(), block);

    for len in [0, 1, 127, 128, BLOCK_SIZE] {
        let bytes: Vec<_> = (0..len).map(|i| i as u8).collect();
        let block = StoredBlock { codec: Codec::None, hash: *blake3::hash(&bytes).as_bytes(), bytes };
        let original = postcard::to_allocvec(&(block.codec, block.hash, &block.bytes)).unwrap();
        assert_eq!(postcard::to_allocvec(&block).unwrap(), original);
        assert_eq!(postcard::from_bytes::<StoredBlock>(&original).unwrap(), block);
        assert!(postcard::from_bytes::<StoredBlock>(&original[..original.len() - 1]).is_err());
    }
}

impl PackAsset {
    /// Encodes the cooked `bytes` of asset `id`: cuts them into blocks and compresses each with
    /// `codec`, keeping a block raw where compression saves less than 1/64 of it. `zstd_level`
    /// is zstd's compression level (1–22): higher levels compress better and encode slower,
    /// while decoding speed barely changes. Encoding is deterministic for a given zstd and
    /// lz4_flex version.
    pub fn encode(
        id: AssetId,
        kind: AssetKind,
        codec: Codec,
        bytes: &[u8],
        dependencies: Vec<AssetId>,
        zstd_level: i32,
    ) -> Result<Self, PackError> {
        Self::encode_on(id, kind, codec, bytes, dependencies, zstd_level, 1)
    }

    /// [`Self::encode`] with up to four threads from the cooker's `workers` budget for a zstd asset
    /// of at least 16 blocks. A budget of zero or one always runs on the calling thread.
    /// Each block is a separate frame, so the cuts between workers change no compressed byte.
    pub fn encode_on(
        id: AssetId,
        kind: AssetKind,
        codec: Codec,
        bytes: &[u8],
        mut dependencies: Vec<AssetId>,
        zstd_level: i32,
        workers: usize,
    ) -> Result<Self, PackError> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_ASSET_SIZE {
            return Err(PackError::Invalid { id, reason: "it is empty or larger than 1 GiB" });
        }
        dependencies.sort_unstable();
        dependencies.dedup();
        if dependencies.contains(&id) {
            return Err(PackError::Invalid { id, reason: "it depends on itself" });
        }
        let count = bytes.len().div_ceil(BLOCK_SIZE);
        let blocks = if workers <= 1 || codec != Codec::Zstd || count < 16 {
            Self::encode_blocks(id, codec, bytes, zstd_level)?
        } else {
            // One compressor per run, one shared source buffer. Join in block order, including
            // on failure, as a serial encoder reports the first block it couldn't compress.
            let run = count.div_ceil(workers.min(4)) * BLOCK_SIZE;
            std::thread::scope(|scope| {
                let handles: Vec<_> = bytes
                    .chunks(run)
                    .map(|slice| scope.spawn(move || Self::encode_blocks(id, codec, slice, zstd_level)))
                    .collect();
                let mut blocks = Vec::with_capacity(count);
                for handle in handles {
                    blocks.extend(handle.join().expect("a pack encoding worker panicked")?);
                }
                Ok::<_, PackError>(blocks)
            })?
        };
        Ok(Self {
            id,
            kind,
            codec,
            dependencies,
            size: bytes.len() as u64,
            hash: *blake3::hash(bytes).as_bytes(),
            blocks,
            pipeline_keys: Vec::new(),
            name: None,
        })
    }

    fn encode_blocks(
        id: AssetId,
        codec: Codec,
        bytes: &[u8],
        zstd_level: i32,
    ) -> Result<Vec<StoredBlock>, PackError> {
        let encode_error = |reason: String| PackError::Encode { id, codec, reason };
        let mut zstd = match codec {
            Codec::Zstd => {
                Some(new_zstd_encoder(zstd_level).map_err(|error| encode_error(error.to_string()))?)
            }
            Codec::None | Codec::Lz4 => None,
        };
        let mut blocks = Vec::with_capacity(bytes.len().div_ceil(BLOCK_SIZE));
        for chunk in bytes.chunks(BLOCK_SIZE) {
            let compressed = match (&mut zstd, codec) {
                (_, Codec::None) => None,
                (_, Codec::Lz4) => Some(lz4_flex::block::compress(chunk)),
                (Some(zstd), Codec::Zstd) => {
                    Some(zstd.compress(chunk).map_err(|error| encode_error(error.to_string()))?)
                }
                (None, Codec::Zstd) => unreachable!("made above for zstd"),
            };
            let (codec, bytes) = match compressed {
                Some(mut compressed) if saves_enough(compressed.len(), chunk.len()) => {
                    // zstd reserves for the worst case. The packer holds every block until layout.
                    compressed.shrink_to_fit();
                    (codec, compressed)
                }
                _ => (Codec::None, chunk.to_vec()),
            };
            blocks.push(StoredBlock { codec, hash: *blake3::hash(&bytes).as_bytes(), bytes });
        }
        Ok(blocks)
    }

    /// Bytes its blocks take in a pack, without alignment padding.
    pub fn stored_len(&self) -> u64 {
        self.blocks.iter().map(|block| block.bytes.len() as u64).sum()
    }

    /// The most bytes it adds to a pack's file: its entry, its rows of blocks, dependencies and pipeline keys,
    /// its name's length and bytes (a nameless asset has a length when another has a name) and its blocks, each
    /// with the most padding that can come before it. A pack's file is at most [`PACK_OVERHEAD`] more than its
    /// assets', so a packer can cap a file's length before laying it out.
    pub fn packed_len(&self) -> u64 {
        let rows = ENTRY_LEN
            + self.blocks.len() * BLOCK_LEN
            + self.dependencies.len() * DEPENDENCY_LEN
            + self.pipeline_keys.len() * PIPELINE_KEY_LEN
            + 2
            + self.name.as_ref().map_or(0, String::len);
        let blocks: u64 = self.blocks.iter().map(|block| block.bytes.len() as u64 + (DATA_ALIGN - 1)).sum();
        rows as u64 + blocks
    }

    /// Checks what [`super::Toc::read`] will check of this asset's entry and blocks.
    fn validate(&self) -> Result<(), PackError> {
        let invalid = |reason| PackError::Invalid { id: self.id, reason };
        if self.size == 0 || self.size > MAX_ASSET_SIZE {
            return Err(invalid("it is empty or larger than 1 GiB"));
        }
        if self.blocks.len() as u64 != self.size.div_ceil(BLOCK_SIZE as u64) {
            return Err(invalid("its block count doesn't match its size"));
        }
        if self.dependencies.windows(2).any(|pair| pair[0] >= pair[1]) || self.dependencies.contains(&self.id)
        {
            return Err(invalid("its dependencies aren't sorted and distinct, or include itself"));
        }
        if !self.pipeline_keys.is_empty() && !self.kind.has_pipeline_keys() {
            return Err(invalid("only a mesh or a variant has pipeline keys"));
        }
        if u16::try_from(self.pipeline_keys.len()).is_err() {
            return Err(invalid("it has more than 65,535 pipeline keys"));
        }
        if self.name.as_ref().is_some_and(|name| name.is_empty() || name.len() > u16::MAX as usize) {
            return Err(invalid("its name is empty or longer than 64 KiB"));
        }
        for (index, block) in (0..).zip(&self.blocks) {
            let len = block_len(self.size, index) as usize;
            let fits = match block.codec {
                Codec::None => block.bytes.len() == len,
                codec if codec == self.codec => !block.bytes.is_empty() && block.bytes.len() < len,
                _ => return Err(invalid("a block's codec is neither the asset's nor none")),
            };
            if !fits {
                return Err(invalid("a block's stored length doesn't fit its codec"));
            }
            debug_assert_eq!(
                blake3::hash(&block.bytes).as_bytes(),
                &block.hash,
                "block hashes are of their bytes"
            );
        }
        Ok(())
    }
}

/// Lays out a pack of one part holding `assets`, in any order: they are sorted by ID, which fixes the
/// table of contents and the data order, so the same assets always make the same bytes.
pub fn write_pack(assets: Vec<PackAsset>) -> Result<Vec<u8>, PackError> {
    write_part(assets, 0, 1, [0; 8])
}

/// Lays out part `part` of a pack of `parts` parts cut as `cut` stamps (the same in every part, zeros for a
/// pack of one part), holding `assets`, as [`write_pack`] lays out a pack (see "Parts" in the
/// [module docs](super)).
pub fn write_part(
    mut assets: Vec<PackAsset>,
    part: u32,
    parts: u32,
    cut: [u8; 8],
) -> Result<Vec<u8>, PackError> {
    if parts == 0 || parts > MAX_PARTS || part >= parts {
        return Err(PackError::PartRange { part, parts });
    }
    if parts == 1 && cut != [0; 8] {
        return Err(PackError::Header("a pack of one part has a cut's stamp"));
    }
    assets.sort_unstable_by_key(|asset| asset.id);
    if let Some(pair) = assets.windows(2).find(|pair| pair[0].id == pair[1].id) {
        return Err(PackError::Duplicate(pair[0].id));
    }
    for asset in &assets {
        asset.validate()?;
    }
    let count = |n: usize| u32::try_from(n).map_err(|_| PackError::Header("more than 2^32 records"));
    let block_count = count(assets.iter().map(|asset| asset.blocks.len()).sum())?;
    let dependency_count = count(assets.iter().map(|asset| asset.dependencies.len()).sum())?;
    let pipeline_key_count = count(assets.iter().map(|asset| asset.pipeline_keys.len()).sum())?;
    let entry_count = count(assets.len())?;

    let mut entries = Vec::with_capacity(assets.len() * ENTRY_LEN);
    let mut blocks = Vec::with_capacity(block_count as usize * BLOCK_LEN);
    let mut dependencies = Vec::with_capacity(dependency_count as usize * DEPENDENCY_LEN);
    let mut pipeline_keys = Vec::with_capacity(pipeline_key_count as usize * PIPELINE_KEY_LEN);
    let (mut first_block, mut first_dependency, mut first_key, mut data_len) = (0u32, 0u32, 0u32, 0u64);
    for asset in &assets {
        let (asset_blocks, asset_dependencies) = (asset.blocks.len() as u32, asset.dependencies.len() as u32);
        // Each asset was validated above: its keys' count fits.
        let asset_keys = asset.pipeline_keys.len() as u16;
        entries.extend_from_slice(&asset.id.to_bytes());
        entries.extend_from_slice(&[asset.kind as u8, asset.codec as u8]);
        entries.extend_from_slice(&asset_keys.to_le_bytes());
        for value in [first_block, asset_blocks, first_dependency, asset_dependencies, first_key] {
            entries.extend_from_slice(&value.to_le_bytes());
        }
        entries.extend_from_slice(&asset.size.to_le_bytes());
        entries.extend_from_slice(&asset.hash);
        for block in &asset.blocks {
            let offset = data_len.next_multiple_of(DATA_ALIGN);
            blocks.extend_from_slice(&offset.to_le_bytes());
            blocks.extend_from_slice(&(block.bytes.len() as u32).to_le_bytes());
            blocks.extend_from_slice(&[block.codec as u8, 0, 0, 0]);
            blocks.extend_from_slice(&block.hash);
            data_len = offset + block.bytes.len() as u64;
        }
        for dependency in &asset.dependencies {
            dependencies.extend_from_slice(&dependency.to_bytes());
        }
        first_block += asset_blocks;
        pipeline_keys.extend(asset.pipeline_keys.iter().flat_map(|key| key.to_row()));
        first_dependency += asset_dependencies;
        first_key += u32::from(asset_keys);
    }

    let mut toc = entries;
    toc.extend_from_slice(&blocks);
    toc.extend_from_slice(&dependencies);
    toc.extend_from_slice(&pipeline_keys);
    let names = names_section(&assets);
    toc.extend_from_slice(&names);
    let names_len = u32::try_from(names.len()).map_err(|_| PackError::Header("more than 4 GiB of names"))?;
    let header = PackHeader {
        entry_count,
        block_count,
        dependency_count,
        pipeline_key_count,
        names_len,
        part,
        parts,
        cut,
        data_offset: (HEADER_LEN + toc.len()) as u64,
        data_len,
        toc_hash: *blake3::hash(&toc).as_bytes(),
    };
    debug_assert_eq!(header.toc_len(), toc.len() as u64);
    // Records are multiples of 16 bytes, so the data starts aligned.
    debug_assert!(header.data_offset.is_multiple_of(DATA_ALIGN));

    let mut out = Vec::with_capacity(usize::try_from(header.file_len()).unwrap_or(0));
    out.extend_from_slice(&header.to_bytes());
    out.extend_from_slice(&toc);
    for block in assets.iter().flat_map(|asset| &asset.blocks) {
        // The data starts aligned, so aligning in the file aligns in the data.
        out.resize(out.len().next_multiple_of(DATA_ALIGN as usize), 0);
        out.extend_from_slice(&block.bytes);
    }
    debug_assert_eq!(out.len() as u64, header.file_len());
    Ok(out)
}

/// The names' section for `assets` in entry order: nothing, if none has a name. Each is at most 64 KiB, as
/// [`PackAsset::validate`] checked.
fn names_section(assets: &[PackAsset]) -> Vec<u8> {
    if assets.iter().all(|asset| asset.name.is_none()) {
        return Vec::new();
    }
    let mut names = Vec::new();
    for asset in assets {
        let name = asset.name.as_deref().unwrap_or_default();
        names.extend_from_slice(&(name.len() as u16).to_le_bytes());
        names.extend_from_slice(name.as_bytes());
    }
    names.resize(names.len().next_multiple_of(NAMES_ALIGN), 0);
    names
}

/// Whether a block compressed from `len` to `stored` bytes is worth decoding: smaller by at
/// least 1/64 (1 KiB of a whole block).
fn saves_enough(stored: usize, len: usize) -> bool {
    stored < len && len - stored >= len / 64
}

/// A zstd encoder for pack blocks: a frame with its content size (so a decoder knows the size
/// up front) but no checksum or dictionary ID, which blake3 hashes and the format make
/// redundant.
fn new_zstd_encoder(level: i32) -> std::io::Result<zstd::bulk::Compressor<'static>> {
    use zstd::zstd_safe::CParameter;
    let mut encoder = zstd::bulk::Compressor::new(level)?;
    encoder.set_parameter(CParameter::ContentSizeFlag(true))?;
    encoder.set_parameter(CParameter::ChecksumFlag(false))?;
    encoder.set_parameter(CParameter::DictIdFlag(false))?;
    Ok(encoder)
}
