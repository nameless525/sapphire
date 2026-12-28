//! Read-only, in-memory host archive experiment on ARM64. This measures
//! encoded sizes. It does not run an M7 simulation or certify the soaks.
//! See m7_archive.py for frozen inputs and native reproduction.
//! Standalone pure-logic tests (chunk-spanning >64 KiB rows + u64 bounds + streaming):
//!   rustc --edition=2024 -O --test --cfg standalone_archive_test designs/tools/archive/m7_archive.rs
#![forbid(unsafe_code)]
#![cfg_attr(standalone_archive_test, allow(dead_code))]

#[cfg(not(standalone_archive_test))]
use sapphire_core::alloc::CountingAllocator;
#[cfg(not(standalone_archive_test))]
#[global_allocator]
static GLOBAL: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);
#[cfg(not(standalone_archive_test))]
use sapphire_gameplay::replay::{
    ARCHITECTURE, ChecksumFile, Player, RecordedTrail, Replay, checksums_file_name,
};
use std::io::{self, Read};
#[cfg(not(standalone_archive_test))]
use std::{fs, path::Path};
#[cfg(not(standalone_archive_test))]
use xxhash_rust::xxh3::xxh3_64;
#[cfg(not(standalone_archive_test))]
use zstd_safe::{self as z, CParameter as C};

const BLOCK: usize = 65_536;
const DEFAULT_MAX_ROW_BYTES: u64 = 16 * 1024 * 1024; // 16 MiB upper safety cap per row

#[derive(Debug, PartialEq, Eq)]
enum ArchiveError {
    TruncatedHeader,
    TruncatedPayload,
    LengthOverflow,
    BoundOverflow,
    RowExceedsLimit { row_bytes: u64, max_bytes: u64 },
    TrailingBytes { extra: u64 },
    Io(io::ErrorKind),
}

fn try_word_u64(p: &[u8]) -> Result<u64, ArchiveError> {
    let b: [u8; 4] = p.get(..4).ok_or(ArchiveError::TruncatedHeader)?.try_into().map_err(|_| ArchiveError::TruncatedHeader)?;
    Ok(u64::from(u32::from_le_bytes(b)))
}

fn word(p: &[u8]) -> usize {
    usize::try_from(try_word_u64(p).expect("truncated u32 field")).expect("u32 exceeded usize")
}

fn put(dst: &mut Vec<u8>, n: usize) {
    dst.extend(u32::try_from(n).unwrap().to_le_bytes());
}

/// Checked libzstd 1.5.7 `ZSTD_COMPRESSBOUND` formula in `u64`, safe on 32-bit hosts.
fn try_zstd_compress_bound_u64(n: u64) -> Result<u64, ArchiveError> {
    let margin = if n < 128 * 1024 { (128 * 1024 - n) >> 11 } else { 0 };
    n.checked_add(n >> 8).and_then(|v| v.checked_add(margin)).ok_or(ArchiveError::BoundOverflow)
}

fn zstd_compress_bound_u64(n: u64) -> u64 {
    try_zstd_compress_bound_u64(n).expect("compress_bound overflowed u64")
}

/// Checked framed byte upper bound over `BLOCK`-sized frames using `u64` arithmetic.
fn try_framed_bound_u64(n: u64, block_bound: u64, tail_bound: impl Fn(usize) -> Result<u64, ArchiveError>) -> Result<u64, ArchiveError> {
    let (full, rem) = (n / BLOCK as u64, (n % BLOCK as u64) as usize);
    let base = full.checked_mul(block_bound).ok_or(ArchiveError::BoundOverflow)?;
    if rem > 0 { base.checked_add(tail_bound(rem)?).ok_or(ArchiveError::BoundOverflow) } else { Ok(base) }
}

fn framed_bound_u64(n: u64, block_bound: u64, tail_bound: impl Fn(usize) -> u64) -> u64 {
    try_framed_bound_u64(n, block_bound, |r| Ok(tail_bound(r))).expect("framed bound overflowed u64")
}

enum RowChunk<'a> {
    Batch { slice: &'a [u8], bodies: &'a [u8], digs: &'a [u8] },
    Oversized { full_row: &'a [u8], body: &'a [u8], dig: &'a [u8; 8] },
}

/// Non-panicking checked row walker with `u64` bounds and strict trailer rejection.
fn walk_rows_checked(
    data: &[u8],
    head: usize,
    count: usize,
    max_row_bytes: u64,
    expected_trailer: Option<usize>,
    mut on_chunk: impl FnMut(RowChunk<'_>),
) -> Result<usize, ArchiveError> {
    let data_len = data.len() as u64;
    let mut p = head as u64;
    if p > data_len { return Err(ArchiveError::TruncatedHeader); }
    let mut left = count;
    let mut bodies = Vec::with_capacity(BLOCK);
    let mut digs = Vec::with_capacity(BLOCK / 4);
    while left > 0 {
        let start = p;
        bodies.clear();
        digs.clear();
        while left > 0 {
            let hdr_end = p.checked_add(4).ok_or(ArchiveError::LengthOverflow)?;
            if hdr_end > data_len { return Err(ArchiveError::TruncatedHeader); }
            let p_u = usize::try_from(p).map_err(|_| ArchiveError::LengthOverflow)?;
            let body_len = try_word_u64(&data[p_u..])?;
            let end = hdr_end.checked_add(body_len).ok_or(ArchiveError::LengthOverflow)?;
            let next_p = end.checked_add(8).ok_or(ArchiveError::LengthOverflow)?;
            let row_len = next_p - p;
            if row_len > max_row_bytes {
                return Err(ArchiveError::RowExceedsLimit { row_bytes: row_len, max_bytes: max_row_bytes });
            }
            if next_p > data_len { return Err(ArchiveError::TruncatedPayload); }
            let end_u = usize::try_from(end).map_err(|_| ArchiveError::LengthOverflow)?;
            let next_u = usize::try_from(next_p).map_err(|_| ArchiveError::LengthOverflow)?;
            if row_len > BLOCK as u64 {
                if p > start { break; }
                let dig: &[u8; 8] = data[end_u..next_u].try_into().map_err(|_| ArchiveError::TruncatedPayload)?;
                on_chunk(RowChunk::Oversized { full_row: &data[p_u..next_u], body: &data[p_u..end_u], dig });
                p = next_p;
                left -= 1;
                break;
            }
            if next_p - start > BLOCK as u64 { break; }
            bodies.extend_from_slice(&data[p_u..end_u]);
            digs.extend_from_slice(&data[end_u..next_u]);
            p = next_p;
            left -= 1;
        }
        if !digs.is_empty() {
            let s_u = usize::try_from(start).map_err(|_| ArchiveError::LengthOverflow)?;
            let p_u = usize::try_from(p).map_err(|_| ArchiveError::LengthOverflow)?;
            on_chunk(RowChunk::Batch { slice: &data[s_u..p_u], bodies: &bodies, digs: &digs });
        }
    }
    if let Some(exp) = expected_trailer {
        let (rem, exp_u) = (data_len - p, exp as u64);
        if rem < exp_u { return Err(ArchiveError::TruncatedPayload); }
        if rem > exp_u { return Err(ArchiveError::TrailingBytes { extra: rem - exp_u }); }
    }
    usize::try_from(p).map_err(|_| ArchiveError::LengthOverflow)
}

fn read_exact_checked<R: Read>(reader: &mut R, dst: &mut [u8], eof_err: ArchiveError) -> Result<(), ArchiveError> {
    let mut filled = 0;
    while filled < dst.len() {
        match reader.read(&mut dst[filled..]) {
            Ok(0) => return Err(eof_err),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(ArchiveError::Io(e.kind())),
        }
    }
    Ok(())
}

/// Bounded-RAM `impl Read` streaming parser (one 64 KiB scratch buffer, `u64` bounds, fail-closed EOF).
fn stream_rows_from_reader<R: Read>(
    reader: &mut R,
    head_skip: u64,
    count: u64,
    expected_trailer: u64,
    max_row_bytes: u64,
    mut on_chunk: impl FnMut(&[u8], bool),
) -> Result<u64, ArchiveError> {
    let mut scratch = vec![0u8; BLOCK];
    let mut total_read = 0u64;
    let mut rem_head = head_skip;
    while rem_head > 0 {
        let take = rem_head.min(BLOCK as u64) as usize;
        read_exact_checked(reader, &mut scratch[..take], ArchiveError::TruncatedHeader)?;
        rem_head -= take as u64;
        total_read = total_read.checked_add(take as u64).ok_or(ArchiveError::LengthOverflow)?;
    }
    let mut hdr = [0u8; 4];
    for _ in 0..count {
        read_exact_checked(reader, &mut hdr, ArchiveError::TruncatedHeader)?;
        let body_len = u64::from(u32::from_le_bytes(hdr));
        let row_bytes = 4u64.checked_add(body_len).and_then(|v| v.checked_add(8)).ok_or(ArchiveError::LengthOverflow)?;
        if row_bytes > max_row_bytes {
            return Err(ArchiveError::RowExceedsLimit { row_bytes, max_bytes: max_row_bytes });
        }
        let payload_and_dig = body_len.checked_add(8).ok_or(ArchiveError::LengthOverflow)?;
        if row_bytes <= BLOCK as u64 {
            let full = row_bytes as usize;
            scratch[..4].copy_from_slice(&hdr);
            read_exact_checked(reader, &mut scratch[4..full], ArchiveError::TruncatedPayload)?;
            on_chunk(&scratch[..full], false);
        } else {
            let first = payload_and_dig.min((BLOCK - 4) as u64) as usize;
            scratch[..4].copy_from_slice(&hdr);
            read_exact_checked(reader, &mut scratch[4..4 + first], ArchiveError::TruncatedPayload)?;
            on_chunk(&scratch[..4 + first], true);
            let mut left = payload_and_dig - first as u64;
            while left > 0 {
                let take = left.min(BLOCK as u64) as usize;
                read_exact_checked(reader, &mut scratch[..take], ArchiveError::TruncatedPayload)?;
                on_chunk(&scratch[..take], true);
                left -= take as u64;
            }
        }
        total_read = total_read.checked_add(row_bytes).ok_or(ArchiveError::LengthOverflow)?;
    }
    let mut rem_trailer = expected_trailer;
    while rem_trailer > 0 {
        let take = rem_trailer.min(BLOCK as u64) as usize;
        read_exact_checked(reader, &mut scratch[..take], ArchiveError::TruncatedPayload)?;
        rem_trailer -= take as u64;
        total_read = total_read.checked_add(take as u64).ok_or(ArchiveError::LengthOverflow)?;
    }
    let mut probe = [0u8; 64];
    loop {
        match reader.read(&mut probe) {
            Ok(0) => break,
            Ok(n) => return Err(ArchiveError::TrailingBytes { extra: n as u64 }),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(ArchiveError::Io(e.kind())),
        }
    }
    Ok(total_read)
}

#[cfg(not(standalone_archive_test))]
struct Frames {
    c: z::CCtx<'static>,
    d: z::DCtx<'static>,
    coded: Vec<u8>,
    decoded: Vec<u8>,
}

#[cfg(not(standalone_archive_test))]
impl Frames {
    fn new(level: i32) -> Self {
        let mut c = z::CCtx::create();
        for p in [
            C::CompressionLevel(level),
            C::ContentSizeFlag(true),
            C::ChecksumFlag(true),
            C::WindowLog(16),
        ] {
            c.set_parameter(p).unwrap();
        }
        let mut d = z::DCtx::create();
        d.set_parameter(z::DParameter::WindowLogMax(16)).unwrap();
        Self {
            c,
            d,
            coded: vec![0; z::compress_bound(BLOCK)],
            decoded: vec![0; BLOCK],
        }
    }

    /// Decode verifying single-segment (`b & 0x3f == 0x24`), exact content size
    /// (`n <= BLOCK == 2^16`), and `WindowLogMax(16)` with zero heap allocation.
    /// Uses single-shot `d.decompress` so `ZSTD_DCtx` stays at its pinned `95,968 B`
    /// footprint (matching `m7_archive_arm64.txt`) without allocating streaming buffers;
    /// single-segment frames have no separate window descriptor so `content_size <= 64 KiB`
    /// strictly bounds the decode window to `<= 2^16`.
    fn decode_with(
        d: &mut z::DCtx<'static>,
        decoded: &mut [u8],
        src: &[u8],
        expected: &[u8],
    ) -> bool {
        let n = expected.len();
        n > 0
            && n <= BLOCK
            && src.len() <= z::compress_bound(n)
            && src.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
            && src.get(4).is_some_and(|b| b & 0x3f == 0x24) // single segment, checksum, no dict
            && z::find_frame_compressed_size(src) == Ok(src.len())
            && z::get_frame_content_size(src).ok() == Some(Some(n as u64))
            && d.decompress(&mut decoded[..n], src) == Ok(n)
            && &decoded[..n] == expected
    }

    fn decode(&mut self, src: &[u8], expected: &[u8]) -> bool {
        Self::decode_with(&mut self.d, &mut self.decoded, src, expected)
    }

    // One concatenation per input file. The source is an independent oracle,
    // never the result of decoding the archive under test.
    fn verify(
        &mut self,
        mut src: &[u8],
        expected: &[u8],
        stored_cap: usize,
        raw_cap: usize,
    ) -> bool {
        if expected.is_empty() || expected.len() > raw_cap || src.len() > stored_cap {
            return false;
        }
        for block in expected.chunks(BLOCK) {
            let span = src.len().min(z::compress_bound(block.len()));
            let Ok(n) = z::find_frame_compressed_size(&src[..span]) else {
                return false;
            };
            if n > span || !self.decode(&src[..n], block) {
                return false;
            }
            src = &src[n..];
        }
        src.is_empty()
    }

    /// Compress and verify in-place reusing `self.coded` / `self.decoded` (zero per-frame heap alloc).
    fn frame(&mut self, src: &[u8]) -> usize {
        let n = self.c.compress2(&mut self.coded[..], src).unwrap();
        assert!(Self::decode_with(
            &mut self.d,
            &mut self.decoded,
            &self.coded[..n],
            src
        ));
        n
    }

    fn controls(&mut self) {
        let mut raw = vec![0; BLOCK];
        blake3::Hasher::new()
            .update(b"opaque")
            .finalize_xof()
            .fill(&mut raw);
        let n = self.frame(&raw);
        assert!(n > raw.len());
        let mut frame = self.coded[..n].to_vec();
        for flag in [1, 2, 4, 8, 16, 32] {
            frame[4] ^= flag;
            assert!(!self.decode(&frame, &raw));
            frame[4] ^= flag;
        }
        assert!(!self.decode(&frame, &vec![0; BLOCK + 1]));
        assert!(!self.decode(&vec![0; self.coded.len() + 1], &raw));
        assert!(!self.decode(&[], &[]));
        assert!(!self.decode(&frame[..n - 1], &raw));
        assert!(!self.decode(&frame, &raw[..BLOCK - 1]));
        frame[n - 1] ^= 1;
        assert!(!self.decode(&frame, &raw));
        frame[n - 1] ^= 1;
        frame.push(0);
        assert!(!self.decode(&frame, &raw));
        let n = self.frame(b"first");
        let f = self.coded[..n].repeat(2);
        assert!(!self.decode(&f, b"first"));
        assert!(!self.decode(&f[..n], b"other"));
        let mut pair = frame[..frame.len() - 1].to_vec();
        pair.extend(&f[..n]);
        raw.extend(b"first");
        let (stored, decoded) = (pair.len(), raw.len());
        assert!(self.verify(&pair, &raw, stored, decoded));
        assert!(!self.verify(&pair, &raw, stored - 1, decoded));
        assert!(!self.verify(&pair, &raw, stored, decoded - 1));
        assert!(!self.verify(&pair[..stored - n], &raw, stored, decoded));
        pair.extend(&f[..n]);
        assert!(!self.verify(&pair, &raw, pair.len(), decoded));
        println!(
            "incompressible {} bound {} CCtx {} DCtx {}",
            frame.len() - 1,
            self.coded.len(),
            self.c.sizeof(),
            self.d.sizeof()
        );
    }
}

#[cfg(not(standalone_archive_test))]
#[derive(Default)]
struct Totals {
    bytes: u64,
    frames: u64,
    plain: [u64; 4],
    aligned: u64,
    split: u64,
    count: u64,
    root: blake3::Hasher,
}

#[cfg(not(standalone_archive_test))]
impl Totals {
    fn add(&mut self, data: &[u8], head: usize, count: usize, coders: &mut [Frames; 4]) {
        self.count += count as u64;
        self.bytes += data.len() as u64;
        self.root
            .update(&(data.len() as u64).to_le_bytes())
            .update(data);
        // Candidate: independent 64 KiB frames verified incrementally in bounded BLOCK buffers
        // (zero full-archive Vec<u8> buffering; D40:514).
        for block in data.chunks(BLOCK) {
            self.frames += 1;
            for (i, c) in coders.iter_mut().enumerate() {
                let n = c.frame(block);
                self.plain[i] += n as u64;
                if i == 0 {
                    assert!(c.verify(&c.coded[..n].to_vec(), block, n, block.len()));
                }
            }
        }
        // Optimistic alternative. Leave envelope bytes raw. Fit whole rows
        // into each 64 KiB source block, or stream >64 KiB chunk-spanning rows
        // cleanly without panicking.
        let c = &mut coders[0];
        let mut restored = Vec::<u8>::new();
        let p = walk_rows_checked(data, head, count, DEFAULT_MAX_ROW_BYTES, None, |chunk| match chunk {
            RowChunk::Batch { slice, bodies, digs } => {
                self.aligned += c.frame(slice) as u64;
                self.split += c.frame(bodies) as u64 + digs.len() as u64;
                let mut decoded = &c.decoded[..bodies.len()];
                restored.clear();
                for dig in digs.chunks_exact(8) {
                    let row_body = try_word_u64(decoded).expect("decoded row header") as usize;
                    let (row, tail) = decoded.split_at(4 + row_body);
                    restored.extend_from_slice(row);
                    restored.extend_from_slice(dig);
                    decoded = tail;
                }
                assert!(decoded.is_empty());
                assert_eq!(restored.as_slice(), slice);
            }
            RowChunk::Oversized { full_row, body, dig } => {
                for block in full_row.chunks(BLOCK) {
                    self.aligned += c.frame(block) as u64;
                }
                restored.clear();
                for block in body.chunks(BLOCK) {
                    self.split += c.frame(block) as u64;
                    restored.extend_from_slice(&c.decoded[..block.len()]);
                }
                self.split += dig.len() as u64;
                restored.extend_from_slice(dig);
                assert_eq!(restored.as_slice(), full_row);
            }
        })
        .expect("checked row walk failed");
        self.aligned += (head + data.len() - p) as u64;
        self.split += (head + data.len() - p) as u64;
    }

    fn report(&self, label: &str) {
        let [p1, p3, p9, p15] = self.plain;
        println!(
            "{label} {} {} {} {p1} {p3} {p9} {p15} {} {} {}",
            self.count,
            self.bytes,
            self.frames,
            self.aligned,
            self.split,
            self.root.finalize()
        );
    }
}

#[cfg(not(standalone_archive_test))]
fn seal(prefix: &[u8]) -> blake3::Hash {
    blake3::Hasher::new()
        .update(b"SREPLAY5")
        .update(prefix)
        .finalize()
}

#[cfg(not(standalone_archive_test))]
fn reference(coders: &mut [Frames; 4]) {
    let mut fixture = [0; 761];
    let mut stdin = io::stdin();
    stdin.read_exact(&mut fixture).unwrap();
    assert_eq!(stdin.read(&mut [0]).unwrap(), 0);
    let mut t = Totals::default();
    for (seg, root) in [
        (
            &fixture[..293],
            "18be27a8349bb47637aed24f4a22b5f315fb433bdcbeeec5ab742a3e52c599bb",
        ),
        (
            &fixture[293..561],
            "ab3a6ffba8b62ef175c7c0e2283930dca8f487a2c1b44392a44c271fe4cdbf01",
        ),
        (
            &fixture[561..],
            "033cb5f96091e44b7fceca0022ca183c5ae121c0e508fdd0669398a335cdc9b3",
        ),
    ] {
        let (body, stored) = seg.split_at(seg.len() - 32);
        let h = seal(body);
        assert_eq!(stored, h.as_bytes());
        assert_eq!(h.to_hex().as_str(), root);
        t.add(seg, 148, word(&seg[112..]), coders);
    }
    // A valid zstd frame for a different history must fail comparison.
    // Change only the high bit of the first closing digest. Keep the final
    // closing value unchanged and give the altered segment a valid seal.
    let mut altered = fixture[..293].to_vec();
    altered[205] ^= 0x80;
    let root = seal(&altered[..261]);
    altered[261..].copy_from_slice(root.as_bytes());
    assert_ne!(&altered[261..], &fixture[261..293]);
    let c = &mut coders[0];
    let n = c.frame(&altered);
    assert!(!Frames::decode_with(
        &mut c.d,
        &mut c.decoded,
        &c.coded[..n],
        &fixture[..293]
    ));
    t.report("handoff");
}

// G1 digests stay in untagged batches. No v5 header asserts layout 11.
// Model gen=1, slot/origin/lean=0. Keep actual axes, buttons, actor IDs.
// Map each before-command to a test TLV with tag=kind+1 and u32 payload.
#[cfg(not(standalone_archive_test))]
fn legacy(root: &Path, coders: &mut [Frames; 4]) {
    let gold = ChecksumFile::parse(
        &fs::read_to_string(root.join(checksums_file_name(ARCHITECTURE))).unwrap(),
    )
    .unwrap();
    assert_eq!(gold.architecture(), ARCHITECTURE);
    assert_eq!(gold.names().count(), 52);
    let mut t = Totals::default();
    let (mut files, mut stored, mut actors, mut cmds) = (0u64, 0u64, 0u64, 0u64);
    for name in gold.names() {
        assert!(sapphire_gameplay::replay::is_valid_name(name));
        let raw = fs::read(root.join(format!("{name}.sreplay"))).unwrap();
        assert!(raw.len() >= 53, "truncated legacy replay header for {name}");
        files += raw.len() as u64;
        stored += coders[0].frame(&raw) as u64;
        let replay = Replay::decode(&raw).unwrap();
        assert_eq!(replay.encode(), raw);
        assert!(matches!(word(&raw[8..]), 1 | 2));
        let mut player = Player::new(replay.clone(), &sapphire_replay::SCENARIOS).unwrap();
        player.run_to_end();
        let played = player.finish();
        played.allocation_gate().unwrap();
        let trail = &played.trail;
        assert_eq!(&RecordedTrail::from_trail(trail), gold.get(name).unwrap());
        let k = replay.commands().len();
        cmds += k as u64;
        let begin = 53usize
            .checked_add(usize::from(raw[48]))
            .expect("scenario header offset overflow");
        let cmd_bytes = k.checked_mul(9).expect("command byte count overflow");
        let cmd_end = begin.checked_add(cmd_bytes).expect("command slice overflow");
        assert!(
            cmd_end <= raw.len(),
            "legacy command slice out of bounds for {name}: {cmd_end} > {}",
            raw.len()
        );
        let mut commands = if k == 0 {
            &[][..]
        } else {
            &raw[begin..cmd_end]
        };
        let mut data = Vec::new();
        for (tick, actions) in replay.actions().enumerate() {
            let mut before = Vec::new();
            while !commands.is_empty() && word(commands) == tick {
                before.extend((u16::from(commands[4]) + 1).to_le_bytes());
                put(&mut before, 4);
                before.extend(&commands[5..9]);
                commands = &commands[9..];
            }
            let mut old = Vec::new();
            actions.write_to(&mut old);
            actors += actions.len() as u64;
            put(&mut data, 31 + before.len() + 15 * actions.len());
            data.extend((tick as u64).to_le_bytes());
            put(&mut data, before.len());
            data.extend(before);
            data.extend((tick as u64).to_le_bytes());
            data.extend([0, 1, 0, 0, 0, 0, old[0]]);
            for row in old[1..].chunks_exact(8) {
                data.extend(&row[..4]);
                data.extend([1, 0, 0, 0, 0, 0]);
                data.extend(&row[4..]);
                data.push(0);
            }
            put(&mut data, 0);
            data.extend(trail.at(tick as u32 + 1).unwrap().to_le_bytes());
        }
        assert!(commands.is_empty());
        t.add(&data, 0, replay.ticks() as usize, coders);
    }
    assert_eq!(
        (t.count, files, actors, cmds),
        (90_558, 163_192, 41_855, 23)
    );
    assert_eq!(t.bytes, 43 * t.count + 15 * actors + 10 * cmds);
    println!(
        "M6 {} 52 files {files} compressed {stored} actors {actors} commands {cmds}",
        ARCHITECTURE
    );
    t.report("G1-model");
}

// One terminal v5 frame. Unit clock, no aliases, no roster cuts. The
// synthetic state image is the next cursor. The event is a 64 B test TLV.
#[cfg(not(standalone_archive_test))]
fn synthetic(first: u64, count: usize, event: bool, coders: &mut [Frames; 4]) {
    let mut data = Vec::with_capacity(200 + count * if event { 107 } else { 43 });
    data.extend(b"SREPLAY\0");
    for item in [5, 2, 11, 1] {
        put(&mut data, item);
    }
    for item in [(1u64 << 40) + 7, 1] {
        data.extend(item.to_le_bytes());
    }
    data.extend(0u8..32);
    data.extend(blake3::hash(&first.to_le_bytes()).as_bytes());
    data.extend(first.to_le_bytes());
    put(&mut data, count);
    data.extend([0; 32]);
    assert_eq!(data.len(), 148);
    let mut entropy = blake3::Hasher::new()
        .update(b"64-byte event")
        .finalize_xof();
    let mut last = 0;
    for i in first..first + count as u64 {
        put(&mut data, if event { 95 } else { 31 });
        data.extend(i.to_le_bytes());
        put(&mut data, 0);
        data.extend(i.to_le_bytes());
        data.extend([0, 1, 0, 0, 0, 0, 0]);
        put(&mut data, if event { 64 } else { 0 });
        if event {
            data.extend(2u16.to_le_bytes());
            put(&mut data, 58);
            let mut payload = [0u8; 58];
            entropy.fill(&mut payload);
            data.extend(payload);
        }
        last = xxh3_64(&(i + 1).to_le_bytes());
        data.extend(last.to_le_bytes());
    }
    data.extend(last.to_le_bytes());
    put(&mut data, 0);
    data.extend(last.to_le_bytes());
    data.extend(seal(&data).as_bytes());
    assert_eq!(data.len(), 200 + count * if event { 107 } else { 43 });
    let mut t = Totals::default();
    t.add(&data, 148, count, coders);
    t.report(if event { "event" } else { "neutral" });
}

#[cfg(not(standalone_archive_test))]
fn main() {
    assert!(sapphire_core::alloc::is_installed() && sapphire_core::alloc::PER_THREAD_COUNTS);
    assert_eq!(z::version_number(), 10507);
    let full = framed_bound_u64(43u64 * 864_000 + 188, z::compress_bound(BLOCK) as u64, |r| {
        z::compress_bound(r) as u64
    });
    let last = framed_bound_u64(43u64 * 864_000 + 200, z::compress_bound(BLOCK) as u64, |r| {
        z::compress_bound(r) as u64
    });
    assert_eq!((full, last), (37_315_460u64, 37_315_472u64));
    assert_eq!(87_599u64 * full + last, 3_268_834_296_012u64);
    let mut coders = [1, 3, 9, 15].map(Frames::new);
    coders[0].controls();
    println!("name controls bytes frames L1 L3 L9 L15 aligned1 split1 BLAKE3");
    reference(&mut coders);
    legacy(Path::new(&std::env::args().nth(1).unwrap()), &mut coders);
    synthetic((1u64 << 32) - 432_000, 864_000, false, &mut coders);
    synthetic((1u64 << 32) - 32_768, 65_536, true, &mut coders);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_spanning_rows_over_64kib_do_not_panic_and_reconstruct_exact() {
        let mut data = vec![0xaa; 148]; // synthetic v5 header
        // Row 0: small (31 B body + 4 B len + 8 B digest = 43 B)
        put(&mut data, 31);
        data.extend([0x11u8; 31]);
        data.extend(0x0102_0304_0506_0708u64.to_le_bytes());

        // Row 1: oversized chunk-spanning row (140,000 B > 2 * 65,536 B!)
        let big_body = 140_000usize;
        put(&mut data, big_body);
        data.extend((0..big_body).map(|i| (i & 0xff) as u8));
        data.extend(0xdead_beef_cafe_babeu64.to_le_bytes());

        // Row 2: trailing small row (64 B body)
        put(&mut data, 64);
        data.extend([0x22u8; 64]);
        data.extend(0x9988_7766_5544_3322u64.to_le_bytes());

        let tail_start = data.len();
        data.extend([0xbb; 52]); // trailer

        let mut reconstructed = Vec::new();
        let mut oversized_seen = 0usize;
        let mut batches_seen = 0usize;
        let end_pos = walk_rows_checked(&data, 148, 3, DEFAULT_MAX_ROW_BYTES, Some(52), |chunk| match chunk {
            RowChunk::Batch { slice, bodies, digs } => {
                batches_seen += 1;
                assert!(slice.len() <= BLOCK);
                let mut cur = bodies;
                let mut rebuilt = Vec::new();
                for dig in digs.chunks_exact(8) {
                    let (row, rest) = cur.split_at(4 + word(cur));
                    rebuilt.extend_from_slice(row);
                    rebuilt.extend_from_slice(dig);
                    cur = rest;
                }
                assert!(cur.is_empty());
                assert_eq!(rebuilt.as_slice(), slice);
                reconstructed.extend_from_slice(&rebuilt);
            }
            RowChunk::Oversized { full_row, body, dig } => {
                oversized_seen += 1;
                assert!(full_row.len() > BLOCK);
                let mut rebuilt = Vec::new();
                for block in body.chunks(BLOCK) {
                    assert!(block.len() <= BLOCK);
                    rebuilt.extend_from_slice(block);
                }
                rebuilt.extend_from_slice(dig);
                assert_eq!(rebuilt.as_slice(), full_row);
                reconstructed.extend_from_slice(&rebuilt);
            }
        })
        .unwrap();
        assert_eq!(end_pos, tail_start);
        assert_eq!(batches_seen, 2);
        assert_eq!(oversized_seen, 1);
        assert_eq!(reconstructed.as_slice(), &data[148..tail_start]);
    }

    #[test]
    fn u64_framed_bounds_match_40_year_soak_without_32bit_overflow() {
        let block_bound = zstd_compress_bound_u64(BLOCK as u64);
        assert_eq!(block_bound, 65_824);
        let full = framed_bound_u64(43u64 * 864_000 + 188, block_bound, |r| {
            zstd_compress_bound_u64(r as u64)
        });
        let last = framed_bound_u64(43u64 * 864_000 + 200, block_bound, |r| {
            zstd_compress_bound_u64(r as u64)
        });
        assert_eq!((full, last), (37_315_460u64, 37_315_472u64));
        assert_eq!(87_599u64 * full + last, 3_268_834_296_012u64);
        assert_eq!(try_zstd_compress_bound_u64(u64::MAX), Err(ArchiveError::BoundOverflow));
    }

    #[test]
    fn corrupt_truncated_oversized_and_trailing_bytes_rejected_without_panic() {
        assert_eq!(walk_rows_checked(&[1, 2], 0, 1, DEFAULT_MAX_ROW_BYTES, None, |_| {}), Err(ArchiveError::TruncatedHeader));
        let mut trunc = Vec::new();
        put(&mut trunc, 100);
        trunc.extend([0u8; 20]);
        assert_eq!(walk_rows_checked(&trunc, 0, 1, DEFAULT_MAX_ROW_BYTES, None, |_| {}), Err(ArchiveError::TruncatedPayload));
        let mut bomb = Vec::new();
        bomb.extend(u32::MAX.to_le_bytes());
        assert_eq!(
            walk_rows_checked(&bomb, 0, 1, DEFAULT_MAX_ROW_BYTES, None, |_| {}),
            Err(ArchiveError::RowExceedsLimit { row_bytes: u64::from(u32::MAX) + 12, max_bytes: DEFAULT_MAX_ROW_BYTES })
        );
        let mut good = Vec::new();
        put(&mut good, 4);
        good.extend([0x55u8; 4]);
        good.extend(0x1122_3344_5566_7788u64.to_le_bytes());
        good.push(0xFF);
        assert_eq!(walk_rows_checked(&good, 0, 1, DEFAULT_MAX_ROW_BYTES, Some(0), |_| {}), Err(ArchiveError::TrailingBytes { extra: 1 }));
    }

    #[test]
    fn bounded_reader_streams_oversized_rows_within_64kib_and_checks_eof() {
        let mut data = vec![0xaa; 148];
        put(&mut data, 31);
        data.extend([0x11u8; 31]);
        data.extend(0x0102_0304_0506_0708u64.to_le_bytes());
        let big_body = 140_000usize;
        put(&mut data, big_body);
        data.extend((0..big_body).map(|i| (i & 0xff) as u8));
        data.extend(0xdead_beef_cafe_babeu64.to_le_bytes());
        let tail_start = data.len();
        data.extend([0xbb; 52]);
        let mut cursor = io::Cursor::new(&data);
        let (mut rebuilt, mut max_chunk_seen) = (Vec::new(), 0usize);
        let total = stream_rows_from_reader(&mut cursor, 148, 2, 52, DEFAULT_MAX_ROW_BYTES, |chunk, _| {
            assert!(chunk.len() <= BLOCK);
            max_chunk_seen = max_chunk_seen.max(chunk.len());
            rebuilt.extend_from_slice(chunk);
        }).unwrap();
        assert_eq!((total, max_chunk_seen), (data.len() as u64, BLOCK));
        assert_eq!(rebuilt.as_slice(), &data[148..tail_start]);
        let mut with_junk = data.clone();
        with_junk.push(0x99);
        assert_eq!(
            stream_rows_from_reader(&mut io::Cursor::new(&with_junk), 148, 2, 52, DEFAULT_MAX_ROW_BYTES, |_, _| {}),
            Err(ArchiveError::TrailingBytes { extra: 1 })
        );
    }
}
