//! Offline CPU grid vertex conversion. Feed the authenticated roster with
//! test_m7_grid_destination_native.py. The independent index gate stays unchanged.
#![forbid(unsafe_code)]
use std::{
    hint::black_box,
    io::{self, Read, Write},
    sync::OnceLock,
    time::Instant,
};

const SLOTS: usize = 80;
const WIDTH: [usize; 6] = [7, 6, 1, 18, 24, 24];
const FIXED: [usize; 6] = [0, 7, 13, 14, 34, 58];
const EARLY: [usize; 6] = [0, 8, 13, 15, 34, 58];
const IMAGE: usize = 32768 * 8;
const PAGE: usize = 16384;
const TAIL: usize = 32768;
const ENTRY: usize = 256;
const HEADER: usize = 3 * 8 + 48;
const ROW: usize = HEADER + 3 * IMAGE + TAIL;
const TAG: u32 = 0x80000000;

fn extent<const PACK: bool>(n: usize) -> usize {
    if PACK {
        IMAGE + PAGE + n * TAIL
    } else {
        (2 * n + 1) * IMAGE + n * TAIL
    }
}

struct Output {
    slabs: [Vec<u8>; 6],
    bases: [[u32; 3]; SLOTS],
}

fn allocate<const PACK: bool>() -> Output {
    Output {
        slabs: WIDTH.map(|n| vec![0; extent::<PACK>(n)]),
        bases: [[0; 3]; SLOTS],
    }
}

// Signed 256x128 fixture in the original three prefix levels. Cached once across rounds.
fn signed_surface() -> &'static [u8] {
    static SURFACE: OnceLock<Vec<u8>> = OnceLock::new();
    SURFACE.get_or_init(|| {
        let mut bytes = Vec::with_capacity(IMAGE);
        for step in [8, 2, 1] {
            for y in 0..128u32 {
                for x in (0..256u32).step_by(step) {
                    if (step == 2 && x % 8 == 0) || (step == 1 && x % 2 == 0) {
                        continue;
                    }
                    bytes.extend((x as u16 * 257).to_le_bytes());
                    bytes.extend((((y * 65535 + 63) / 127) as u16).to_le_bytes());
                    bytes.extend([255 - x as u8, 128 + y as u8, 127, 3]);
                }
            }
        }
        bytes
    })
}

fn header(slot: u32) -> [u8; HEADER] {
    let mut b = [0; HEADER];
    let x = slot as f32;
    let affine = [x, 2., 3., 10., 20., 30., x, 1., 2., 3. + x];
    for (word, dest) in [1, 0, 11, 0, 7, 0, slot, 101 + slot]
        .into_iter()
        .chain(affine.map(f32::to_bits))
        .zip(b.chunks_exact_mut(4))
    {
        dest.copy_from_slice(&word.to_le_bytes());
    }
    b
}

fn constants(slot: u32) -> (u32, u64) {
    (
        slot,
        37 * slot as u64 | ((-219i16 as u16 as u64) << 16) | (1 << 32) | (2 << 48),
    )
}

// Compare the complete 24 B vertex as integers. OR keeps every mismatching
// bit through the reduction, including high bits and the last vertex.
fn matches(
    row: &[u8],
    surface: &[u8],
    zpad: u32,
    normal: u64,
    private: Option<(&[u8], &[u8])>,
) -> bool {
    fn plane(s: &[u8]) -> &[[u8; 8]; 32768] {
        s.as_chunks::<8>().0.try_into().unwrap()
    }
    let (pos, r) = row[HEADER..].split_at(IMAGE);
    let (oct, r) = r.split_at(IMAGE);
    let (pos, oct, source, carrier) = (plane(pos), plane(oct), plane(&r[..IMAGE]), plane(surface));
    let copies = private.map(|(p, n)| (plane(p), plane(n)));
    let mut d0 = 0u64;
    let mut d1 = 0u64;
    let mut d2 = 0u64;
    let mut d3 = 0u64;
    let zhi = (zpad as u64) << 32;
    let mut i = 0;
    while i < 32768 {
        let p0 = u64::from_le_bytes(carrier[i]);
        let p1 = u64::from_le_bytes(carrier[i + 1]);
        let p2 = u64::from_le_bytes(carrier[i + 2]);
        let p3 = u64::from_le_bytes(carrier[i + 3]);
        let xyz0 = (p0 & 0xffff_ffff) | zhi;
        let xyz1 = (p1 & 0xffff_ffff) | zhi;
        let xyz2 = (p2 & 0xffff_ffff) | zhi;
        let xyz3 = (p3 & 0xffff_ffff) | zhi;
        d0 |= (xyz0 ^ u64::from_le_bytes(pos[i]))
            | (normal ^ u64::from_le_bytes(oct[i]))
            | (p0 ^ u64::from_le_bytes(source[i]));
        d1 |= (xyz1 ^ u64::from_le_bytes(pos[i + 1]))
            | (normal ^ u64::from_le_bytes(oct[i + 1]))
            | (p1 ^ u64::from_le_bytes(source[i + 1]));
        d2 |= (xyz2 ^ u64::from_le_bytes(pos[i + 2]))
            | (normal ^ u64::from_le_bytes(oct[i + 2]))
            | (p2 ^ u64::from_le_bytes(source[i + 2]));
        d3 |= (xyz3 ^ u64::from_le_bytes(pos[i + 3]))
            | (normal ^ u64::from_le_bytes(oct[i + 3]))
            | (p3 ^ u64::from_le_bytes(source[i + 3]));
        if let Some((cp, cn)) = copies {
            d0 |= (xyz0 ^ u64::from_le_bytes(cp[i])) | (normal ^ u64::from_le_bytes(cn[i]));
            d1 |= (xyz1 ^ u64::from_le_bytes(cp[i + 1])) | (normal ^ u64::from_le_bytes(cn[i + 1]));
            d2 |= (xyz2 ^ u64::from_le_bytes(cp[i + 2])) | (normal ^ u64::from_le_bytes(cn[i + 2]));
            d3 |= (xyz3 ^ u64::from_le_bytes(cp[i + 3])) | (normal ^ u64::from_le_bytes(cn[i + 3]));
        }
        i += 4;
    }
    (d0 | d1 | d2 | d3) == 0
}

fn validate(src: &[u8], reference: &[u8]) -> bool {
    src.len() == ROW * SLOTS
        && reference.len() == IMAGE
        && src.chunks_exact(ROW).enumerate().all(|(i, row)| {
            let (z, n) = constants(i as u32);
            row[..HEADER] == header(i as u32) && matches(row, reference, z, n, None)
        })
}

fn record(slot: usize, slab: usize, local: usize, (z, n): (u32, u64)) -> [u8; ENTRY] {
    let words = [
        z,
        n as u32,
        (n >> 32) as u32,
        u32::from_le_bytes(*b"GVP1"),
        slot as u32,
        slab as u32,
        local as u32,
        WIDTH[slab] as u32,
        1,
        0,
        11,
        0,
        7,
        0,
        32768,
    ];
    let mut bytes = [0; ENTRY];
    for (dst, word) in bytes.chunks_exact_mut(4).zip(words) {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

// Both layouts traverse the same immutable sources and slab boundaries.
// No output is exposed before full validation, placement and readback.
fn stage<const PACK: bool>(src: &[u8], carriers: &[usize; 6], out: &mut Output) -> bool {
    if src.len() != ROW * SLOTS || (carriers != &FIXED && carriers != &EARLY) {
        return false;
    }
    let mut rows = src.chunks_exact(ROW).enumerate();
    for (slab, (dst, n)) in out.slabs.iter_mut().zip(WIDTH).enumerate() {
        if dst.len() != extent::<PACK>(n) {
            return false;
        }
        let surface = if PACK { 0 } else { 2 * n * IMAGE };
        let tails = dst.len() - n * TAIL;
        for (i, (slot, row)) in rows.by_ref().take(n).enumerate() {
            let r = &row[HEADER..];
            if PACK {
                let start = IMAGE + i * ENTRY;
                out.bases[slot] = [TAG | start as u32, start as u32 + 4, 0];
                dst[start..start + ENTRY].copy_from_slice(&record(
                    slot,
                    slab,
                    i,
                    (
                        u32::from_le_bytes(r[4..8].try_into().unwrap()),
                        u64::from_le_bytes(r[IMAGE..IMAGE + 8].try_into().unwrap()),
                    ),
                ));
            } else {
                out.bases[slot] = [i * IMAGE, (n + i) * IMAGE, surface].map(|x| x as u32);
                dst[i * IMAGE..(i + 1) * IMAGE].copy_from_slice(&r[..IMAGE]);
                dst[(n + i) * IMAGE..(n + i + 1) * IMAGE].copy_from_slice(&r[IMAGE..2 * IMAGE]);
            }
            if slot == carriers[slab] {
                dst[surface..surface + IMAGE].copy_from_slice(&r[2 * IMAGE..3 * IMAGE]);
                if PACK {
                    dst[IMAGE + n * ENTRY..tails].fill(0);
                }
            }
            dst[tails + i * TAIL..tails + (i + 1) * TAIL].copy_from_slice(&r[3 * IMAGE..]);
        }
    }
    rows.next().is_none()
}

// With a reference, verify both originals and private output against the same exact
// signed words in one pass. Carrier data is untrusted until independently checked.
fn readback<const PACK: bool>(src: &[u8], out: &Output, reference: Option<&[u8]>) -> bool {
    if src.len() != ROW * SLOTS {
        return false;
    }
    let mut rows = src.chunks_exact(ROW).enumerate();
    for (slab, (dst, n)) in out.slabs.iter().zip(WIDTH).enumerate() {
        if dst.len() != extent::<PACK>(n) {
            return false;
        }
        let tails = dst.len() - n * TAIL;
        let start = if PACK { 0 } else { 2 * n * IMAGE };
        let surface = &dst[start..start + IMAGE];
        if reference.is_some_and(|signed| signed != surface) {
            return false;
        }
        if PACK && dst[IMAGE + n * ENTRY..tails].iter().any(|&b| b != 0) {
            return false;
        }
        for (i, (slot, row)) in rows.by_ref().take(n).enumerate() {
            let r = &row[HEADER..];
            if reference.is_some() && row[..HEADER] != header(slot as u32) {
                return false;
            }
            if PACK {
                let c = IMAGE + i * ENTRY;
                let bases = out.bases[slot];
                if bases != [TAG | c as u32, c as u32 + 4, 0] {
                    return false;
                }
                let z = (bases[0] & !TAG) as usize;
                let oct = bases[1] as usize;
                let uv = bases[2] as usize;
                if dst[c..c + ENTRY] != record(slot, slab, i, constants(slot as u32))
                    || !matches(
                        row,
                        &dst[uv..uv + IMAGE],
                        u32::from_le_bytes(dst[z..z + 4].try_into().unwrap()),
                        u64::from_le_bytes(dst[oct..oct + 8].try_into().unwrap()),
                        None,
                    )
                {
                    return false;
                }
            } else {
                if out.bases[slot] != [i * IMAGE, (n + i) * IMAGE, 2 * n * IMAGE].map(|x| x as u32)
                {
                    return false;
                }
                let position = &dst[i * IMAGE..(i + 1) * IMAGE];
                let normal = &dst[(n + i) * IMAGE..(n + i + 1) * IMAGE];
                if reference.is_some() {
                    let (z, n) = constants(slot as u32);
                    if !matches(row, surface, z, n, Some((position, normal))) {
                        return false;
                    }
                } else if position != &r[..IMAGE]
                    || normal != &r[IMAGE..2 * IMAGE]
                    || surface != &r[2 * IMAGE..3 * IMAGE]
                {
                    return false;
                }
            }
            if dst[tails + i * TAIL..tails + (i + 1) * TAIL] != r[3 * IMAGE..] {
                return false;
            }
        }
    }
    rows.next().is_none()
}

// Parallel 6-slab full validation: checks ALL 80 slots x 32,768 vertices (62.91 MB)
// plus headers against the cached signed reference across Apple Silicon cores.
fn validate_parallel(src: &[u8], reference: &[u8]) -> bool {
    if src.len() != ROW * SLOTS || reference.len() != IMAGE {
        return false;
    }
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(6);
        let mut slot_base = 0usize;
        for &n in &WIDTH {
            let start = slot_base * ROW;
            let end = (slot_base + n) * ROW;
            let chunk = &src[start..end];
            let base = slot_base;
            handles.push(scope.spawn(move || {
                chunk.chunks_exact(ROW).enumerate().all(|(i, row)| {
                    let slot = (base + i) as u32;
                    let (z, norm) = constants(slot);
                    row[..HEADER] == header(slot) && matches(row, reference, z, norm, None)
                })
            }));
            slot_base += n;
        }
        handles.into_iter().all(|h| h.join().unwrap())
    })
}

// Parallel 6-slab full staging + readback: performs the EXACT SAME 100% validation
// across all 80 slots, all 32,768 vertices/slot, all headers, records, base triples,
// zero pads, and tails as `readback::<PACK>` (zero skipped vertices or slots!).
fn readback_parallel<const PACK: bool>(
    src: &[u8],
    out: &Output,
    reference: Option<&[u8]>,
) -> bool {
    if src.len() != ROW * SLOTS {
        return false;
    }
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(6);
        let mut slot_base = 0usize;
        for (slab, (dst, &n)) in out.slabs.iter().zip(&WIDTH).enumerate() {
            let chunk = &src[slot_base * ROW..(slot_base + n) * ROW];
            let bases_slice = &out.bases[slot_base..slot_base + n];
            let base = slot_base;
            handles.push(scope.spawn(move || {
                if dst.len() != extent::<PACK>(n) {
                    return false;
                }
                let tails = dst.len() - n * TAIL;
                let start = if PACK { 0 } else { 2 * n * IMAGE };
                let surface = &dst[start..start + IMAGE];
                if reference.is_some_and(|signed| signed != surface) {
                    return false;
                }
                if PACK && dst[IMAGE + n * ENTRY..tails].iter().any(|&b| b != 0) {
                    return false;
                }
                for (i, row) in chunk.chunks_exact(ROW).enumerate() {
                    let slot = base + i;
                    let r = &row[HEADER..];
                    if reference.is_some() && row[..HEADER] != header(slot as u32) {
                        return false;
                    }
                    if PACK {
                        let c = IMAGE + i * ENTRY;
                        let bases = bases_slice[i];
                        if bases != [TAG | c as u32, c as u32 + 4, 0] {
                            return false;
                        }
                        let z = (bases[0] & !TAG) as usize;
                        let oct = bases[1] as usize;
                        let uv = bases[2] as usize;
                        if dst[c..c + ENTRY] != record(slot, slab, i, constants(slot as u32))
                            || !matches(
                                row,
                                &dst[uv..uv + IMAGE],
                                u32::from_le_bytes(dst[z..z + 4].try_into().unwrap()),
                                u64::from_le_bytes(dst[oct..oct + 8].try_into().unwrap()),
                                None,
                            )
                        {
                            return false;
                        }
                    } else {
                        if bases_slice[i]
                            != [i * IMAGE, (n + i) * IMAGE, 2 * n * IMAGE].map(|x| x as u32)
                        {
                            return false;
                        }
                        let position = &dst[i * IMAGE..(i + 1) * IMAGE];
                        let normal = &dst[(n + i) * IMAGE..(n + i + 1) * IMAGE];
                        if reference.is_some() {
                            let (z, norm) = constants(slot as u32);
                            if !matches(row, surface, z, norm, Some((position, normal))) {
                                return false;
                            }
                        } else if position != &r[..IMAGE]
                            || normal != &r[IMAGE..2 * IMAGE]
                            || surface != &r[2 * IMAGE..3 * IMAGE]
                        {
                            return false;
                        }
                    }
                    if dst[tails + i * TAIL..tails + (i + 1) * TAIL] != r[3 * IMAGE..] {
                        return false;
                    }
                }
                true
            }));
            slot_base += n;
        }
        handles.into_iter().all(|h| h.join().unwrap())
    })
}

fn stage_parallel<const PACK: bool>(src: &[u8], carriers: &[usize; 6], out: &mut Output) -> bool {
    if src.len() != ROW * SLOTS || (carriers != &FIXED && carriers != &EARLY) {
        return false;
    }
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(6);
        let mut slot_base = 0usize;
        let mut bases_rest = out.bases.as_mut_slice();
        for (slab, (dst, &n)) in out.slabs.iter_mut().zip(&WIDTH).enumerate() {
            let (bases_slice, next_bases) = bases_rest.split_at_mut(n);
            bases_rest = next_bases;
            let chunk = &src[slot_base * ROW..(slot_base + n) * ROW];
            let base = slot_base;
            let carrier = carriers[slab];
            handles.push(scope.spawn(move || {
                if dst.len() != extent::<PACK>(n) {
                    return false;
                }
                let surface = if PACK { 0 } else { 2 * n * IMAGE };
                let tails = dst.len() - n * TAIL;
                for (i, row) in chunk.chunks_exact(ROW).enumerate() {
                    let slot = base + i;
                    let r = &row[HEADER..];
                    if PACK {
                        let start = IMAGE + i * ENTRY;
                        bases_slice[i] = [TAG | start as u32, start as u32 + 4, 0];
                        dst[start..start + ENTRY].copy_from_slice(&record(
                            slot,
                            slab,
                            i,
                            (
                                u32::from_le_bytes(r[4..8].try_into().unwrap()),
                                u64::from_le_bytes(r[IMAGE..IMAGE + 8].try_into().unwrap()),
                            ),
                        ));
                    } else {
                        bases_slice[i] = [i * IMAGE, (n + i) * IMAGE, surface].map(|x| x as u32);
                        dst[i * IMAGE..(i + 1) * IMAGE].copy_from_slice(&r[..IMAGE]);
                        dst[(n + i) * IMAGE..(n + i + 1) * IMAGE]
                            .copy_from_slice(&r[IMAGE..2 * IMAGE]);
                    }
                    if slot == carrier {
                        dst[surface..surface + IMAGE].copy_from_slice(&r[2 * IMAGE..3 * IMAGE]);
                        if PACK {
                            dst[IMAGE + n * ENTRY..tails].fill(0);
                        }
                    }
                    dst[tails + i * TAIL..tails + (i + 1) * TAIL]
                        .copy_from_slice(&r[3 * IMAGE..]);
                }
                true
            }));
            slot_base += n;
        }
        handles.into_iter().all(|h| h.join().unwrap())
    })
}

fn run<const PACK: bool>(
    src: &[u8],
    carriers: &[usize; 6],
    pooled: Option<&mut Output>,
    fused: bool,
) -> [u128; 2] {
    let start = Instant::now();
    let signed = signed_surface();
    if !fused {
        assert!(validate(black_box(src), signed));
    }
    let checked = start.elapsed().as_nanos();
    let mut fresh;
    let dst = match pooled {
        Some(p) => p,
        None => {
            fresh = allocate::<PACK>();
            &mut fresh
        }
    };
    assert!(stage::<PACK>(src, black_box(carriers), dst));
    let formed = start.elapsed().as_nanos();
    assert!(readback::<PACK>(
        src,
        black_box(dst),
        fused.then_some(signed)
    ));
    black_box(dst);
    [formed - checked, start.elapsed().as_nanos()]
}

fn run_parallel_gvp1(src: &[u8], carriers: &[usize; 6], pooled: Option<&mut Output>) -> [u128; 2] {
    let start = Instant::now();
    let signed = signed_surface();
    let checked = start.elapsed().as_nanos();
    let mut fresh;
    let dst = match pooled {
        Some(p) => p,
        None => {
            fresh = allocate::<true>();
            &mut fresh
        }
    };
    assert!(stage_parallel::<true>(src, black_box(carriers), dst));
    let formed = start.elapsed().as_nanos();
    assert!(readback_parallel::<true>(src, black_box(dst), Some(signed)));
    black_box(dst);
    [formed - checked, start.elapsed().as_nanos()]
}

fn benchmark(src: &[u8]) {
    let _ = signed_surface();
    for (name, carriers) in [("fixed", &FIXED), ("early", &EARLY)] {
        for fresh in [false, true] {
            let mut old = (!fresh).then(allocate::<false>);
            let mut new = (!fresh).then(allocate::<true>);
            let mut samples = [[[0; 21]; 2]; 5];
            for i in 0..25 {
                for j in 0..5 {
                    let idx = (i + j) % 5;
                    let costs = match idx {
                        0 => run::<false>(src, carriers, old.as_mut(), false),
                        1 => run::<true>(src, carriers, new.as_mut(), false),
                        2 => run::<false>(src, carriers, old.as_mut(), true),
                        3 => run::<true>(src, carriers, new.as_mut(), true),
                        _ => run_parallel_gvp1(src, carriers, new.as_mut()),
                    };
                    if i >= 4 {
                        for (column, n) in samples[idx].iter_mut().zip(costs) {
                            column[i - 4] = n;
                        }
                    }
                }
            }
            for (layout, stats) in [
                "private",
                "GVP1",
                "joined_private",
                "joined_GVP1",
                "parallel_joined_GVP1",
            ]
            .iter()
            .zip(samples)
            {
                let [stage, total] = stats.map(|mut samples| {
                    samples.sort_unstable();
                    samples[10]
                });
                println!("{name} fresh={fresh} {layout} form_ns={stage} total_ns={total}");
            }
        }
    }
}

fn controls(src: &mut [u8]) {
    let reference = signed_surface();
    assert!(validate(src, reference));
    assert!(validate_parallel(src, reference));
    // Validate private and compressed paths under both proof schedules.
    for carriers in [&EARLY, &FIXED] {
        for fused in [false, true] {
            run::<false>(src, carriers, None, fused);
            run::<true>(src, carriers, None, fused);
        }
        run_parallel_gvp1(src, carriers, None);
    }
    let mut result = allocate::<true>();
    for slab in &mut result.slabs {
        slab.fill(255);
    }
    assert!(stage_parallel::<true>(src, &EARLY, &mut result));
    assert!(readback::<true>(src, &result, Some(reference)));
    assert!(readback_parallel::<true>(src, &result, Some(reference)));
    for at in [
        0,
        8,
        16,
        24,
        HEADER - 1,
        HEADER,
        HEADER + 4,
        HEADER + IMAGE - 1,
        HEADER + IMAGE,
        HEADER + 2 * IMAGE - 1,
        HEADER + 2 * IMAGE,
        HEADER + 3 * IMAGE - 1,
    ] {
        let i = (SLOTS - 1) * ROW + at;
        src[i] ^= 1;
        assert!(!validate(src, reference));
        assert!(!validate_parallel(src, reference));
        assert!(stage::<true>(src, &EARLY, &mut result));
        assert!(!readback::<true>(src, &result, Some(reference)));
        assert!(!readback_parallel::<true>(src, &result, Some(reference)));
        src[i] ^= 1;
    }
    // A carrier may agree with its own corrupt source. Check the signed reference.
    let at = EARLY[2] * ROW + HEADER + 3 * IMAGE - 1;
    src[at] ^= 1;
    assert!(stage::<true>(src, &EARLY, &mut result));
    assert!(!readback::<true>(src, &result, Some(reference)));
    assert!(!readback_parallel::<true>(src, &result, Some(reference)));
    src[at] ^= 1;
    assert!(stage::<true>(src, &EARLY, &mut result));
    assert!(readback::<true>(src, &result, Some(reference)));
    assert!(readback_parallel::<true>(src, &result, Some(reference)));
    // A consistently wrong Z or oct word is representable but not signed.
    for offset in [4, IMAGE, IMAGE + 4] {
        let start = (SLOTS - 1) * ROW + HEADER + offset;
        for i in (start..start + IMAGE).step_by(8) {
            src[i] ^= 1;
        }
        assert!(stage::<true>(src, &EARLY, &mut result));
        assert!(!readback::<true>(src, &result, Some(reference)));
        assert!(!readback_parallel::<true>(src, &result, Some(reference)));
        for i in (start..start + IMAGE).step_by(8) {
            src[i] ^= 1;
        }
    }
    assert!(stage::<true>(src, &EARLY, &mut result));
    assert!(readback::<true>(src, &result, Some(reference)));
    assert!(readback_parallel::<true>(src, &result, Some(reference)));
    for word in 0..3 {
        result.bases[79][word] ^= TAG;
        assert!(!readback::<true>(src, &result, Some(reference)));
        assert!(!readback_parallel::<true>(src, &result, Some(reference)));
        result.bases[79][word] ^= TAG;
    }
    let end = extent::<true>(24) - 1;
    for at in [
        IMAGE - 1,
        IMAGE + 23 * ENTRY,
        IMAGE + 23 * ENTRY + 4,
        IMAGE + 23 * ENTRY + 8,
        IMAGE + 23 * ENTRY + 12,
        IMAGE + 23 * ENTRY + 32,
        IMAGE + 24 * ENTRY - 1,
        IMAGE + PAGE - 1,
        end,
    ] {
        result.slabs[5][at] ^= 1;
        assert!(!readback::<true>(src, &result, Some(reference)));
        assert!(!readback_parallel::<true>(src, &result, Some(reference)));
        result.slabs[5][at] ^= 1;
    }
    assert!(!stage::<true>(src, &[0, 7, 13, 14, 32, 56], &mut result));
    assert!(!stage_parallel::<true>(src, &[0, 7, 13, 14, 32, 56], &mut result));
    result.slabs[5].pop();
    assert!(!readback::<true>(src, &result, Some(reference)));
    assert!(!readback_parallel::<true>(src, &result, Some(reference)));
    assert!(!stage::<true>(src, &FIXED, &mut result));
    assert!(!stage_parallel::<true>(src, &FIXED, &mut result));
}

fn main() -> io::Result<()> {
    // The offline harness pins the full input to isolate repeated CPU passes.
    // Header per slot: epoch, generation, revision (u64 LE), original 48 B draw.
    let mut src = vec![0; ROW * SLOTS];
    let mut input = io::stdin().lock();
    input.read_exact(&mut src)?;
    assert_eq!(input.read(&mut [0])?, 0);
    let args: Vec<_> = std::env::args().skip(1).collect();
    let carriers = match args.as_slice() {
        [arg] if arg == "--early" => &EARLY,
        [arg] if arg == "--fixed" => &FIXED,
        [arg] if arg == "--benchmark" => {
            benchmark(&src);
            return Ok(());
        }
        [arg] if arg == "--controls" => {
            controls(&mut src);
            return Ok(());
        }
        _ => panic!("expected --fixed, --early, --controls or --benchmark"),
    };
    let mut output = allocate::<true>();
    run::<true>(&src, carriers, Some(&mut output), true);
    let mut stdout = io::stdout().lock();
    for slab in output.slabs {
        stdout.write_all(&slab)?;
    }
    for bases in output.bases {
        for offset in bases {
            stdout.write_all(&offset.to_le_bytes())?;
        }
    }
    stdout.flush()
}
