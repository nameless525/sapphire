use super::*;
use crate::material::{MaterialFamily, MaterialFlags};
use crate::mesh::PositionFormat;

const ZSTD_LEVEL: i32 = 19;

fn id(byte: u8) -> AssetId {
    AssetId::from_bytes([byte; 16])
}

/// Deterministic bytes: runs of a repeating pattern (compressible) or xorshift noise.
fn data(len: usize, seed: u32, compressible: bool) -> Vec<u8> {
    let mut state = seed.max(1);
    (0..len)
        .map(|index| {
            if compressible {
                ((index / 7) as u32 ^ seed) as u8
            } else {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            }
        })
        .collect()
}

struct Sample {
    id: AssetId,
    codec: Codec,
    bytes: Vec<u8>,
    dependencies: Vec<AssetId>,
}

fn samples() -> Vec<Sample> {
    let sample = |byte, codec, bytes, dependencies| Sample { id: id(byte), codec, bytes, dependencies };
    vec![
        sample(9, Codec::Zstd, data(3 * BLOCK_SIZE + 1234, 1, true), vec![id(2), id(5)]),
        sample(2, Codec::Lz4, data(BLOCK_SIZE, 2, true), vec![]),
        sample(5, Codec::Zstd, data(1, 3, true), vec![id(2)]),
        sample(7, Codec::None, data(BLOCK_SIZE + 1, 4, true), vec![]),
        // Noise doesn't compress, so its blocks are stored raw.
        sample(3, Codec::Zstd, data(2 * BLOCK_SIZE + 17, 5, false), vec![]),
        sample(4, Codec::Lz4, data(100, 6, false), vec![id(9)]),
    ]
}

fn encode(sample: &Sample) -> PackAsset {
    PackAsset::encode(
        sample.id,
        AssetKind::Mesh,
        sample.codec,
        &sample.bytes,
        sample.dependencies.clone(),
        ZSTD_LEVEL,
    )
    .expect("encode")
}

fn pack() -> Vec<u8> {
    write_pack(samples().iter().map(encode).collect()).expect("write")
}

#[test]
fn packs_round_trip() {
    let bytes = pack();
    let reader = PackReader::new(&bytes).expect("open");
    let toc = reader.toc();
    let ids: Vec<AssetId> = toc.entries().iter().map(|entry| entry.id).collect();
    assert_eq!(ids, [2, 3, 4, 5, 7, 9].map(id), "sorted by ID");
    for sample in samples() {
        let entry = toc.find(sample.id).expect("listed");
        assert_eq!(
            (entry.kind, entry.codec, entry.size),
            (AssetKind::Mesh, sample.codec, sample.bytes.len() as u64)
        );
        assert_eq!(entry.block_count() as usize, sample.bytes.len().div_ceil(BLOCK_SIZE));
        assert_eq!(toc.dependencies(entry), sample.dependencies.as_slice());
        let read = reader.read(sample.id).expect("read");
        assert_eq!(read.as_slice(), sample.bytes.as_slice());
        assert!((read.as_ptr() as usize).is_multiple_of(16), "decoded assets are aligned for rkyv");
        for block in toc.blocks(entry) {
            assert!(block.offset.is_multiple_of(16));
        }
    }
    assert_eq!(reader.read(id(1)).unwrap_err(), PackError::Missing(id(1)));

    // Compressible data shrinks; noise is stored raw rather than "compressed" larger.
    let block_codecs = |byte| -> Vec<Codec> {
        toc.blocks(toc.find(id(byte)).unwrap()).iter().map(|block| block.codec).collect()
    };
    assert_eq!(block_codecs(9), [Codec::Zstd; 4]);
    assert_eq!(block_codecs(2), [Codec::Lz4]);
    assert_eq!(block_codecs(7), [Codec::None; 2]);
    assert_eq!(block_codecs(3), [Codec::None; 3]);
    assert_eq!(block_codecs(4), [Codec::None]);
    let stored: u64 =
        toc.entries().iter().map(|entry| toc.stored_range(entry).end - toc.stored_range(entry).start).sum();
    let size: u64 = toc.entries().iter().map(|entry| entry.size).sum();
    assert!(stored < size, "{stored} stored for {size}");
}

#[test]
fn any_block_decodes_on_its_own() {
    let bytes = pack();
    let reader = PackReader::new(&bytes).expect("open");
    let sample = &samples()[0];
    for index in [3, 0, 2, 1] {
        let block = reader.read_block(sample.id, index).expect("read block");
        let start = index as usize * BLOCK_SIZE;
        assert_eq!(block, sample.bytes[start..(start + BLOCK_SIZE).min(sample.bytes.len())]);
    }
    assert!(matches!(reader.read_block(sample.id, 4), Err(PackError::Invalid { .. })));
}

#[test]
fn splitting_a_zstd_asset_between_workers_preserves_every_block() {
    let mut bytes = data(16 * BLOCK_SIZE + 313, 31, true);
    bytes[BLOCK_SIZE..2 * BLOCK_SIZE].copy_from_slice(&data(BLOCK_SIZE, 22, false));
    let sample = Sample { id: id(1), codec: Codec::Zstd, bytes, dependencies: vec![id(3), id(2), id(3)] };
    let expected = encode(&sample);
    assert_eq!(expected.blocks[0].codec, Codec::Zstd);
    assert_eq!(expected.blocks[1].codec, Codec::None);
    for workers in [2, 3, 4] {
        let actual = PackAsset::encode_on(
            sample.id,
            AssetKind::Mesh,
            sample.codec,
            &sample.bytes,
            sample.dependencies.clone(),
            ZSTD_LEVEL,
            workers,
        )
        .unwrap();
        assert!(actual == expected, "same encoding with {workers} workers");
    }
}

#[test]
fn packing_is_deterministic() {
    let mut reversed: Vec<PackAsset> = samples().iter().map(encode).collect();
    reversed.reverse();
    assert_eq!(write_pack(reversed).expect("write"), pack(), "input order doesn't matter");
    assert_eq!(encode(&samples()[0]), encode(&samples()[0]));
}

#[test]
fn bad_inputs_are_refused_when_packing() {
    let mut twice: Vec<PackAsset> = samples().iter().map(encode).collect();
    twice.push(encode(&samples()[1]));
    assert_eq!(write_pack(twice).unwrap_err(), PackError::Duplicate(id(2)));
    let encode_bytes = |bytes: &[u8], dependencies| {
        PackAsset::encode(id(1), AssetKind::Texture, Codec::Lz4, bytes, dependencies, 3)
    };
    assert!(matches!(encode_bytes(&[], vec![]), Err(PackError::Invalid { .. })));
    assert!(matches!(encode_bytes(&[1], vec![id(1)]), Err(PackError::Invalid { .. })));
    let mut asset = encode_bytes(&[1, 2, 3], vec![id(3), id(2), id(3)]).expect("encode");
    assert_eq!(asset.dependencies, [id(2), id(3)], "sorted and distinct");
    asset.size = 4;
    assert!(matches!(write_pack(vec![asset]), Err(PackError::Invalid { .. })));
}

/// A pack of three of [`samples`], two with names, one of them not ASCII.
fn named_pack() -> Vec<u8> {
    let names = [(id(9), "player"), (id(5), "\u{6b69}\u{304d}")];
    let mut assets: Vec<PackAsset> = samples().iter().take(3).map(encode).collect();
    for asset in &mut assets {
        asset.name = names.iter().find(|(id, _)| *id == asset.id).map(|(_, name)| (*name).to_owned());
    }
    write_pack(assets).expect("write")
}

/// Names come back on the assets they were given to, and the data stays aligned behind them.
#[test]
fn names_round_trip_and_a_pack_without_any_has_no_section() {
    let bytes = named_pack();
    let reader = PackReader::new(&bytes).expect("reads");
    let toc = reader.toc();
    let named: Vec<(AssetId, &str)> = toc.named().map(|(entry, name)| (entry.id, name)).collect();
    assert_eq!(named, [(id(5), "\u{6b69}\u{304d}"), (id(9), "player")], "in ID order");
    assert!(toc.header().names_len > 0 && toc.header().names_len.is_multiple_of(16));
    assert!(toc.header().data_offset.is_multiple_of(DATA_ALIGN));
    for (sample, _) in samples().iter().take(3).zip(0..) {
        assert_eq!(&reader.read(sample.id).expect("reads")[..], &sample.bytes[..]);
    }

    let bare = pack();
    let reader = PackReader::new(&bare).expect("reads");
    assert_eq!(reader.toc().header().names_len, 0);
    assert_eq!(reader.toc().named().count(), 0);
}

#[test]
fn bad_names_are_refused_writing_and_reading() {
    let refused = |name: String| {
        let mut asset = encode(&samples()[1]);
        asset.name = Some(name);
        matches!(write_pack(vec![asset]), Err(PackError::Invalid { .. }))
    };
    assert!(refused(String::new()));
    assert!(refused("x".repeat(usize::from(u16::MAX) + 1)));

    let good = named_pack();
    let header = PackHeader::read(&good).expect("reads");
    let names = header.data_offset as usize - header.names_len as usize;
    let reason = |edit: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = good.clone();
        edit(&mut bytes);
        rehash(&mut bytes);
        match PackReader::new(&bytes) {
            Err(PackError::Toc { part: "name", reason, .. }) => reason,
            other => panic!("expected a bad name, got {other:?}"),
        }
    };
    // Entries sort 2, 5, 9: the first has none, so the second's length is two bytes in.
    assert_eq!(good[names..names + 2], [0, 0]);
    let second = names + 2;
    assert_eq!(
        reason(&|bytes| bytes[second..second + 2].copy_from_slice(&u16::MAX.to_le_bytes())),
        "names run past their section"
    );
    assert_eq!(reason(&|bytes| bytes[second + 2] = 0xff), "a name isn't UTF-8");
    let end = header.data_offset as usize;
    assert_eq!(reason(&|bytes| bytes[end - 1] = 1), "bytes follow the last name that aren't its padding",);

    let mut bytes = good.clone();
    bytes[60] ^= 1;
    rehash(&mut bytes);
    assert_eq!(PackHeader::read(&bytes), Err(PackError::Header("the names' length isn't a multiple of 16")));
}

/// Recomputes the table of contents' and the header's hashes after an edit, so tests reach
/// the structural checks behind them.
fn rehash(bytes: &mut [u8]) {
    let header = PackHeader::read(bytes).or_else(|_| {
        // The edit may have broken the header hash; fix it first.
        let hash = blake3::hash(&bytes[..HASHED_HEADER_LEN]);
        bytes[HASHED_HEADER_LEN..HASHED_HEADER_LEN + 32].copy_from_slice(hash.as_bytes());
        PackHeader::read(bytes)
    });
    let toc_end = header.map_or(HEADER_LEN, |header| header.data_offset as usize);
    let toc_hash = blake3::hash(&bytes[HEADER_LEN..toc_end]);
    bytes[64..96].copy_from_slice(toc_hash.as_bytes());
    let hash = blake3::hash(&bytes[..HASHED_HEADER_LEN]);
    bytes[HASHED_HEADER_LEN..HASHED_HEADER_LEN + 32].copy_from_slice(hash.as_bytes());
}

/// Opens the pack and reads every asset in it.
fn read_all(bytes: &[u8]) -> Result<(), PackError> {
    let reader = PackReader::new(bytes)?;
    for entry in reader.toc().entries() {
        reader.read(entry.id)?;
    }
    Ok(())
}

#[test]
fn bad_headers_are_rejected() {
    let good = pack();
    let edit = |offset: usize, value: &[u8], fix_hashes: bool| {
        let mut bytes = good.clone();
        bytes[offset..offset + value.len()].copy_from_slice(value);
        if fix_hashes {
            rehash(&mut bytes);
        }
        PackReader::new(&bytes).map(|_| ())
    };
    assert_eq!(edit(0, b"SPAX", false), Err(PackError::NotAPack));
    let other = PACK_VERSION + 1;
    assert_eq!(edit(4, &other.to_le_bytes(), false), Err(PackError::UnsupportedVersion(other)));
    let older = PACK_VERSION - 1;
    assert_eq!(edit(4, &older.to_le_bytes(), false), Err(PackError::UnsupportedVersion(older)));
    assert_eq!(edit(20, &7u32.to_le_bytes(), false), Err(PackError::HeaderHash));
    assert_eq!(edit(160, &1u32.to_le_bytes(), false), Err(PackError::UnsupportedSignature(1)));
    assert!(matches!(edit(200, &[1], false), Err(PackError::Header(_))), "signature bytes while unsigned");
    // With matching hashes, the fields themselves are checked.
    assert!(matches!(edit(12, &1u32.to_le_bytes(), true), Err(PackError::Header(_))), "flags");
    assert!(matches!(edit(16, &4096u32.to_le_bytes(), true), Err(PackError::Header(_))), "block size");
    assert!(matches!(edit(104, &[1], true), Err(PackError::Header(_))), "a stamp in a pack of one part");
    assert!(matches!(edit(112, &[1], true), Err(PackError::Header(_))), "reserved");
    assert!(matches!(edit(96, &1u32.to_le_bytes(), true), Err(PackError::Header(_))), "part 1 of 1");
    assert!(matches!(edit(100, &0u32.to_le_bytes(), true), Err(PackError::Header(_))), "no parts");
    let too_many = MAX_PARTS + 1;
    assert!(matches!(edit(100, &too_many.to_le_bytes(), true), Err(PackError::Header(_))), "too many parts");
    assert!(
        matches!(edit(20, &7u32.to_le_bytes(), true), Err(PackError::Header(_))),
        "counts against length"
    );
    assert!(matches!(edit(40, &999u64.to_le_bytes(), true), Err(PackError::Header(_))), "data offset");
    assert!(matches!(edit(48, &1u64.to_le_bytes(), true), Err(PackError::Header(_))), "data length");
    assert!(edit(0, b"SPAK", true).is_ok(), "an edit that changes nothing");
}

#[test]
fn bad_tables_of_contents_are_rejected() {
    let good = pack();
    let entries = HEADER_LEN;
    let header = PackHeader::read(&good).unwrap();
    let blocks = entries + header.entry_count as usize * ENTRY_LEN;
    // Any edit without fixing the hash: the hash catches it.
    for offset in [entries, entries + 17, blocks + 9, good.len() - 1 - header.data_len as usize] {
        let mut bytes = good.clone();
        bytes[offset] ^= 0x40;
        assert_eq!(PackReader::new(&bytes).unwrap_err(), PackError::TocHash, "byte {offset}");
    }
    // With matching hashes, each record is checked.
    let edit = |offset: usize, value: &[u8]| {
        let mut bytes = good.clone();
        bytes[offset..offset + value.len()].copy_from_slice(value);
        rehash(&mut bytes);
        match PackReader::new(&bytes) {
            Err(PackError::Toc { reason, .. }) => reason,
            other => panic!("expected an inconsistent table of contents, got {other:?}"),
        }
    };
    let second = entries + ENTRY_LEN;
    assert!(edit(second, &[0; 16]).contains("sorted"), "unsorted IDs");
    assert!(edit(second, &good[entries..entries + 16]).contains("sorted"), "a repeated ID");
    assert!(edit(entries + 16, &[u8::MAX]).contains("kind"));
    assert!(edit(entries + 17, &[7]).contains("codec"));
    assert!(edit(entries + 18, &[1]).contains("pipeline key"), "a count the table doesn't hold");
    assert!(edit(entries + 36, &[1]).contains("pipeline key"), "a first key out of order");
    assert!(edit(entries + 40, &(5 * BLOCK_SIZE as u64).to_le_bytes()).contains("block count"));
    assert!(edit(entries + 40, &0u64.to_le_bytes()).contains("empty"));
    assert!(edit(entries + 20, &1u32.to_le_bytes()).contains("order"), "first block");
    assert!(edit(blocks, &3u64.to_le_bytes()).contains("aligned"), "block offset");
    assert!(edit(blocks + 12, &[2]).contains("codec"), "an lz4 asset's block claims zstd");
    // Asset 3's first block (the table's second) is noise, stored raw.
    let raw_block = blocks + BLOCK_LEN;
    assert!(
        edit(raw_block + 8, &1u32.to_le_bytes()).contains("stored length"),
        "raw blocks hold their whole length"
    );
    // The entry for asset 9 lists two dependencies; make them unsorted.
    let deps = blocks + header.block_count as usize * BLOCK_LEN;
    let last_two = deps + (header.dependency_count as usize - 2) * DEPENDENCY_LEN;
    let mut swapped = good[last_two + 16..last_two + 32].to_vec();
    swapped.extend_from_slice(&good[last_two..last_two + 16]);
    assert!(edit(last_two, &swapped).contains("dependencies"));
}

#[test]
fn bad_blocks_are_rejected_and_only_their_asset_fails() {
    let good = pack();
    let reader = PackReader::new(&good).unwrap();
    let toc = reader.toc();
    for sample in samples() {
        let entry = toc.find(sample.id).unwrap();
        for (index, block) in (0..).zip(toc.blocks(entry)) {
            let mut bytes = good.clone();
            bytes[(block.offset + u64::from(block.stored_len) / 2) as usize] ^= 1;
            let corrupt = PackReader::new(&bytes).expect("the table of contents is intact");
            assert_eq!(
                corrupt.read(sample.id).unwrap_err(),
                PackError::BlockHash { id: sample.id, block: index }
            );
            assert_eq!(
                corrupt.read_block(sample.id, index).unwrap_err(),
                PackError::BlockHash { id: sample.id, block: index }
            );
            for other in samples().iter().filter(|other| other.id != sample.id) {
                assert_eq!(corrupt.read(other.id).unwrap().as_slice(), other.bytes.as_slice());
            }
        }
    }
}

#[test]
fn truncated_and_extended_files_are_rejected() {
    let good = pack();
    for len in [0, 3, HEADER_LEN - 1, HEADER_LEN, HEADER_LEN + 10, good.len() / 2, good.len() - 1] {
        assert!(
            matches!(PackReader::new(&good[..len]), Err(PackError::Truncated { .. })),
            "{len} of {} bytes",
            good.len()
        );
    }
    let mut longer = good.clone();
    longer.push(0);
    assert!(matches!(PackReader::new(&longer), Err(PackError::Header(_))));
}

#[test]
fn every_byte_that_is_read_is_covered() {
    // A small pack, so every byte can be flipped in turn.
    let assets = [
        (id(1), Codec::Zstd, data(300, 1, true)),
        (id(2), Codec::Lz4, data(200, 2, true)),
        (id(3), Codec::None, data(33, 3, false)),
    ];
    let good = write_pack(
        assets
            .iter()
            .map(|(id, codec, bytes)| {
                let mut asset =
                    PackAsset::encode(*id, AssetKind::Material, *codec, bytes, vec![], 3).unwrap();
                asset.name = Some(format!("asset {id}"));
                asset
            })
            .collect(),
    )
    .unwrap();
    let reader = PackReader::new(&good).unwrap();
    let toc = reader.toc();
    let mut used = vec![false; good.len()];
    used[..toc.header().data_offset as usize].fill(true);
    for entry in toc.entries() {
        for block in toc.blocks(entry) {
            used[block.offset as usize..block.range().end as usize].fill(true);
        }
    }
    for (index, used) in used.iter().enumerate() {
        let mut bytes = good.clone();
        bytes[index] ^= 0x01;
        let result = read_all(&bytes);
        if *used {
            assert!(result.is_err(), "flipping byte {index} went unnoticed");
        } else {
            assert_eq!(result, Ok(()), "byte {index} is alignment padding, never read");
        }
    }
}

#[test]
fn malformed_compressed_blocks_fail_to_decode_without_panicking() {
    // Blocks whose hashes match but whose bytes aren't what their codec says: what a packer bug
    // would write. Decoders must reject them, not panic.
    for codec in [Codec::Lz4, Codec::Zstd] {
        let bytes = data(4000, 7, true);
        let mut asset = PackAsset::encode(id(1), AssetKind::Mesh, codec, &bytes, vec![], 3).unwrap();
        let block = &mut asset.blocks[0];
        assert_eq!(block.codec, codec);
        block.bytes.truncate(block.bytes.len() / 2);
        block.hash = *blake3::hash(&block.bytes).as_bytes();
        let pack = write_pack(vec![asset]).unwrap();
        let reader = PackReader::new(&pack).unwrap();
        assert!(
            matches!(reader.read(id(1)), Err(PackError::Decode { codec: c, .. }) if c == codec),
            "{codec}"
        );
    }
    // An asset whose blocks decode but whose recorded hash is wrong.
    let mut asset =
        PackAsset::encode(id(1), AssetKind::Mesh, Codec::Lz4, &data(500, 1, true), vec![], 3).unwrap();
    asset.hash[0] ^= 1;
    let pack = write_pack(vec![asset]).unwrap();
    assert_eq!(PackReader::new(&pack).unwrap().read(id(1)).unwrap_err(), PackError::AssetHash { id: id(1) });
}

fn mesh_with_keys(byte: u8, keys: Vec<PipelineKey>) -> PackAsset {
    let mut asset =
        PackAsset::encode(id(byte), AssetKind::Mesh, Codec::Lz4, &[byte; 64], Vec::new(), ZSTD_LEVEL)
            .unwrap();
    asset.pipeline_keys = keys;
    asset
}

fn two_keys() -> [PipelineKey; 2] {
    let key = |flags, format, reflection| PipelineKey {
        family: MaterialFamily::AnimeCharacter,
        flags,
        format,
        reflection,
    };
    [
        key(MaterialFlags::OUTLINE, PositionFormat::Float32, true),
        key(MaterialFlags::empty(), PositionFormat::Unorm16, false),
    ]
}

#[test]
fn table_queries_accept_local_copies_and_reject_matching_ranges_from_other_tables() {
    let [outlined, plain] = two_keys();
    let table = |byte, dependency, key| {
        let mut asset = mesh_with_keys(byte, vec![key]);
        asset.dependencies = vec![id(dependency)];
        let bytes = write_pack(vec![asset]).unwrap();
        PackReader::new(&bytes).unwrap().toc
    };
    let toc = table(1, 2, outlined);
    let entry = toc.entries()[0];
    assert_eq!(toc.entry_index(&entry), Some(0));
    assert_eq!(toc.pipeline_keys_of(&entry), [outlined]);
    assert_eq!(toc.dependencies(&entry), [id(2)]);
    assert_eq!(toc.blocks(&entry).len(), 1);
    for other in [table(3, 4, plain), table(1, 4, plain)] {
        let foreign = &other.entries()[0];
        assert_eq!(toc.entry_index(foreign), None);
        assert!(std::panic::catch_unwind(|| toc.blocks(foreign)).is_err());
        assert!(std::panic::catch_unwind(|| toc.dependencies(foreign)).is_err());
        assert!(std::panic::catch_unwind(|| toc.pipeline_keys_of(foreign)).is_err());
        assert!(std::panic::catch_unwind(|| toc.stored_range(foreign)).is_err());
        assert!(matches!(
            toc.decode_asset(foreign, &[], &mut Decoder::default()),
            Err(PackError::Invalid { .. })
        ));
    }
}

#[test]
fn a_meshs_pipeline_keys_are_its_own_in_slot_order() {
    let [outlined, plain] = two_keys();
    let rig = PackAsset::encode(id(5), AssetKind::Rig, Codec::Lz4, &[5; 64], Vec::new(), ZSTD_LEVEL).unwrap();
    let bytes = write_pack(vec![
        mesh_with_keys(9, vec![plain, outlined, plain]),
        rig,
        mesh_with_keys(2, vec![outlined]),
        mesh_with_keys(7, Vec::new()),
    ])
    .unwrap();
    let reader = PackReader::new(&bytes).unwrap();
    let toc = reader.toc();
    assert_eq!(toc.header().pipeline_key_count, 4);
    let of = |byte| toc.pipeline_keys_of(toc.find(id(byte)).unwrap());
    assert_eq!(of(2), [outlined]);
    assert_eq!(of(5), []);
    assert_eq!(of(7), []);
    assert_eq!(of(9), [plain, outlined, plain]);
    assert_eq!(toc.pipeline_keys(), [outlined, plain, outlined, plain], "in entry order");
}

/// A costume variant's keys (M6 W19), what wearing it adds to its base's, are held as a mesh's are.
#[test]
fn a_variants_pipeline_keys_are_its_own() {
    let [outlined, plain] = two_keys();
    let mut variant =
        PackAsset::encode(id(4), AssetKind::Variant, Codec::Lz4, &[4; 64], Vec::new(), ZSTD_LEVEL).unwrap();
    variant.pipeline_keys = vec![outlined];
    let bytes = write_pack(vec![mesh_with_keys(2, vec![plain]), variant]).unwrap();
    let reader = PackReader::new(&bytes).unwrap();
    let toc = reader.toc();
    assert_eq!(toc.pipeline_keys_of(toc.find(id(4)).unwrap()), [outlined]);
    assert_eq!(toc.pipeline_keys(), [plain, outlined]);
}

#[test]
fn pipeline_keys_a_reader_cant_trust_are_refused() {
    let [outlined, plain] = two_keys();
    let rig = PackAsset::encode(id(1), AssetKind::Rig, Codec::Lz4, &[1; 64], Vec::new(), ZSTD_LEVEL).unwrap();
    // The writer refuses them on anything but a mesh.
    let mut keyed_rig = rig.clone();
    keyed_rig.pipeline_keys = vec![plain];
    assert!(matches!(write_pack(vec![keyed_rig]), Err(PackError::Invalid { .. })));

    let good = write_pack(vec![mesh_with_keys(2, vec![plain, outlined]), rig]).unwrap();
    let header = PackHeader::read(&good).unwrap();
    let entries = HEADER_LEN;
    // Sorted by ID: the rig, then the mesh.
    let (rig_entry, mesh_entry) = (entries, entries + ENTRY_LEN);
    let keys = HEADER_LEN + (header.toc_len() as usize) - 2 * PIPELINE_KEY_LEN;
    let edit = |offset: usize, value: &[u8]| {
        let mut bytes = good.clone();
        bytes[offset..offset + value.len()].copy_from_slice(value);
        rehash(&mut bytes);
        PackReader::new(&bytes).unwrap_err()
    };
    let reason = |error| match error {
        PackError::Toc { reason, .. } => reason,
        other => panic!("expected an inconsistent table of contents, got {other:?}"),
    };
    assert_eq!(reason(edit(keys, &[9])), "unknown material family");
    assert_eq!(reason(edit(keys + 1, &[9])), "unknown position format");
    assert_eq!(reason(edit(keys + 4, &[0xff; 4])), "unknown material flags");
    assert_eq!(reason(edit(keys + 2, &[2])), "unknown reflection byte");
    assert_eq!(reason(edit(keys + 3, &[1])), "reserved bytes aren't zero");
    assert_eq!(reason(edit(rig_entry + 18, &[1])), "only a mesh or a variant has pipeline keys");
    assert_eq!(reason(edit(mesh_entry + 18, &[3])), "pipeline keys run past the table");
    assert_eq!(reason(edit(mesh_entry + 18, &[1])), "blocks, dependencies or keys belong to no entry");
    assert_eq!(reason(edit(mesh_entry + 36, &[1])), "pipeline keys aren't in entry order");
}

#[test]
fn a_pack_of_the_format_before_is_refused() {
    let mut bytes = write_pack(vec![mesh_with_keys(2, Vec::new())]).unwrap();
    bytes[4..8].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(PackReader::new(&bytes).unwrap_err(), PackError::UnsupportedVersion(1));
}

/// Format 4, before parts, had zeros where format 5 says which part a file is: it's refused, saying to cook
/// again, and a newer format says which build reads it.
#[test]
fn a_pack_from_before_parts_is_refused_with_what_to_do() {
    let mut bytes = write_pack(vec![mesh_with_keys(2, Vec::new())]).unwrap();
    bytes[4..8].copy_from_slice(&4u32.to_le_bytes());
    bytes[96..104].fill(0);
    let refused = PackReader::new(&bytes).unwrap_err();
    assert_eq!(refused, PackError::UnsupportedVersion(4));
    assert_eq!(
        refused.to_string(),
        "pack format 4 is older than this build's 6: cook the content again (`cargo xtask content`)"
    );
    bytes[4..8].copy_from_slice(&7u32.to_le_bytes());
    let refused = PackReader::new(&bytes).unwrap_err().to_string();
    assert!(refused.contains("newer than this build's 6"), "{refused}");
}

#[test]
fn a_part_says_which_it_is_and_its_name_says_the_same() {
    let bytes = write_part(vec![mesh_with_keys(2, Vec::new())], 2, 3, *b"cut stmp").unwrap();
    let header = *PackReader::new(&bytes).unwrap().toc().header();
    assert_eq!((header.part, header.parts, header.cut), (2, 3, *b"cut stmp"));
    assert_eq!(PackReader::new(&write_pack(Vec::new()).unwrap()).unwrap().toc().header().cut, [0; 8]);
    let range = |part, parts| write_part(Vec::new(), part, parts, *b"cut stmp");
    assert!(matches!(range(3, 3), Err(PackError::PartRange { part: 3, parts: 3 })), "a part past its pack's");
    assert!(matches!(range(0, MAX_PARTS + 1), Err(PackError::PartRange { .. })));
    assert!(matches!(range(0, 1), Err(PackError::Header(_))), "a stamp on a pack of one part");
    assert!(
        write_part(Vec::new(), 1, 4, *b"cut stmp").is_ok_and(|part| PackReader::new(&part).is_ok()),
        "empty"
    );

    assert_eq!(
        (part_name("zone_district", 0), part_name("zone_district", 12)),
        ("zone_district".into(), "zone_district.12".into())
    );
    for part in [0, 1, 9, 10, MAX_PARTS - 1] {
        assert_eq!(pack_of_part(&part_name("vo_en", part)), ("vo_en", part));
    }
    // Only a whole number from 1, with no leading zero, is a part's.
    for name in ["shared", "a.0", "a.01", "a.", "a.1x", "a.-1"] {
        assert_eq!(pack_of_part(name), (name, 0), "{name}");
    }
}

#[test]
fn a_packs_length_is_at_most_its_assets_packed_lengths_and_the_overhead() {
    let mut named = mesh_with_keys(200, two_keys().to_vec());
    named.name = Some("a clip's name".into());
    let assets: Vec<PackAsset> = samples()
        .into_iter()
        .map(|sample| {
            PackAsset::encode(sample.id, AssetKind::Rig, sample.codec, &sample.bytes, sample.dependencies, 3)
                .unwrap()
        })
        .chain([named])
        .collect();
    let bound: u64 = assets.iter().map(PackAsset::packed_len).sum::<u64>() + PACK_OVERHEAD;
    let len = write_pack(assets).unwrap().len() as u64;
    assert!(len <= bound && bound - len < 16 * 64, "{len} against {bound}");
}

#[test]
fn metadata_admission_reserves_the_decoded_names_as_well_as_the_wire_table() {
    let mut assets: Vec<_> = (1..=32)
        .map(|n| PackAsset::encode(id(n), AssetKind::Mesh, Codec::None, &[1; 16], vec![], 3).unwrap())
        .collect();
    let plain = write_pack(assets.clone()).unwrap();
    for (index, asset) in assets.iter_mut().enumerate() {
        asset.name = Some(format!("asset-{index}"));
    }
    let named = write_pack(assets).unwrap();
    let header = PackHeader::read(&named).unwrap();
    let fixed = HEADER_LEN as u64
        + header.toc_len()
        + u64::from(header.entry_count) * size_of::<Entry>() as u64
        + u64::from(header.block_count) * size_of::<Block>() as u64;
    let budget = PackMetadataBudget::new(fixed);
    let mut read = budget.begin().unwrap();
    assert!(matches!(read.toc_read_len(&header, named.len() as u64), Err(PackError::MetadataBudget { .. })));
    drop(read);
    let mut read = budget.begin().unwrap();
    read.toc_read_len(&PackHeader::read(&plain).unwrap(), plain.len() as u64).unwrap();
}
