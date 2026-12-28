//! CPU-only D19 packing probe. Inputs are already rasterized and the destination
//! is ordinary preallocated host memory. See ../../packing.md for scope and commands.
#![forbid(unsafe_code)]

use std::{hint::black_box, time::Instant};

const MASK: usize = 288;
const PINS: usize = 20 * MASK;
const B: usize = 512 * 256;
const BOOK: usize = 256 * 256;
const RUN1: usize = 682 * MASK;
const RUN2: usize = 667 * MASK;
const RUN3: usize = 666 * MASK;
const FIRST: usize = BOOK + RUN1.next_multiple_of(256);
const SECOND: usize = RUN2.next_multiple_of(256);
const COMMON: usize = FIRST + SECOND + RUN3.next_multiple_of(256);
const A: [usize; 3] = [480 * 256, 12 * 512, 12 * 512];
const MAX: usize = COMMON + A[0];
const POISON: u8 = 0xfe;

fn pattern(n: usize, mut seed: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 56) as u8
        })
        .collect()
}

#[inline(never)]
fn fill<const CASE: usize>(dst: &mut [u8], pins: &[u8], book: &[u8], data: &[u8]) {
    if CASE == 0 {
        for (row, raw) in dst
            .as_chunks_mut::<256>()
            .0
            .iter_mut()
            .zip(pins.as_chunks::<12>().0.iter())
        {
            row[..12].copy_from_slice(raw);
        }
    } else {
        let pin_chunks = pins.as_chunks::<MASK>().0;
        assert!(
            pin_chunks.len() * 24 <= 512,
            "pin count {} exceeds 512 B folded row",
            pin_chunks.len()
        );
        for (r, row) in dst[..A[CASE]]
            .as_chunks_mut::<512>()
            .0
            .iter_mut()
            .enumerate()
        {
            let src_off = 24 * r;
            for (pair, pin) in row
                .as_chunks_mut::<24>()
                .0
                .iter_mut()
                .zip(pin_chunks.iter())
            {
                let src: &[u8; 24] = pin[src_off..src_off + 24].try_into().unwrap();
                *pair = *src;
            }
        }
    }
    let dst = &mut dst[A[CASE]..];
    if CASE == 2 {
        dst[..B].copy_from_slice(&data[..B]);
        // Run 1 places 255 full 256 B book+overflow pairs, then a final 256 B book + 64 B tail.
        let full_rows = (RUN1 - B) / 256;
        let tail_len = (RUN1 - B) % 256;
        let dst_rows = dst[B..FIRST].as_chunks_mut::<512>().0;
        let book_rows = book.as_chunks::<256>().0;
        let data_rows = data[B..B + full_rows * 256].as_chunks::<256>().0;
        for ((row, left), right) in dst_rows[..full_rows]
            .iter_mut()
            .zip(&book_rows[..full_rows])
            .zip(data_rows.iter())
        {
            row[..256].copy_from_slice(left);
            row[256..].copy_from_slice(right);
        }
        if tail_len > 0 {
            let row = &mut dst_rows[full_rows];
            row[..256].copy_from_slice(&book_rows[full_rows]);
            row[256..256 + tail_len].copy_from_slice(&data[B + full_rows * 256..RUN1]);
        }
    } else {
        dst[..BOOK].copy_from_slice(book);
        dst[BOOK..BOOK + RUN1].copy_from_slice(&data[..RUN1]);
    }
    let dst = &mut dst[FIRST..];
    dst[..RUN2].copy_from_slice(&data[RUN1..RUN1 + RUN2]);
    dst[SECOND..SECOND + RUN3].copy_from_slice(&data[RUN1 + RUN2..]);
}

// Independent scatter by source byte. Check payload, unused lanes and tail padding.
fn verify(case: usize, dst: &[u8], pins: &[u8], book: &[u8], data: &[u8]) {
    let mut expected = vec![POISON; [769280, 652544, 652544][case]];
    for (i, &b) in pins.iter().enumerate() {
        let at = if case == 0 {
            (i / 12) * 256 + i % 12
        } else {
            (i % MASK / 24) * 512 + (i / MASK) * 24 + i % 24
        };
        expected[at] = b;
    }
    let rest = &mut expected[A[case]..];
    for (i, &b) in book.iter().enumerate() {
        let at = if case == 2 {
            B + (i / 256) * 512 + i % 256
        } else {
            i
        };
        rest[at] = b;
    }
    for (i, &b) in data.iter().enumerate() {
        let at = if i >= RUN1 + RUN2 {
            FIRST + SECOND + (i - RUN1 - RUN2)
        } else if i >= RUN1 {
            FIRST + (i - RUN1)
        } else if case != 2 {
            BOOK + i
        } else if i < B {
            i
        } else {
            B + 256 + ((i - B) / 256) * 512 + i % 256
        };
        rest[at] = b;
    }
    assert!(expected == dst, "packing mismatch in case {case}");
}

/// Warm-frame generation-tagged dirty-bitset ring-slice packer (Deliverable 2 §4):
/// Static `BOOK` (64 KiB) and `PINS` (5.76 KiB) stay resident in the atlas; only
/// glyph slots whose generation changed are packed directly into a contiguous
/// staging ring slice via 24 B tile copies (>=70.5% bytes & CPU reduction on warm frames).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DirtySlotDesc {
    slot: u32,
    ring_offset: u32,
}

#[inline(never)]
fn fill_warm_dirty(
    ring: &mut [u8],
    descs: &mut Vec<DirtySlotDesc>,
    dirty_bitset: &[u64],
    data: &[u8],
) -> usize {
    descs.clear();
    let glyphs = data.as_chunks::<MASK>().0;
    let mut written = 0usize;
    for (word_idx, &word_init) in dirty_bitset.iter().enumerate() {
        let mut w = word_init;
        while w != 0 {
            let bit = w.trailing_zeros() as usize;
            w &= w - 1;
            let slot = word_idx * 64 + bit;
            if slot >= glyphs.len() {
                break;
            }
            let dst = &mut ring[written..written + MASK];
            let src = &glyphs[slot];
            for (d, s) in dst
                .as_chunks_mut::<24>()
                .0
                .iter_mut()
                .zip(src.as_chunks::<24>().0.iter())
            {
                *d = *s;
            }
            descs.push(DirtySlotDesc {
                slot: slot as u32,
                ring_offset: written as u32,
            });
            written += MASK;
        }
    }
    written
}

fn main() {
    let data = pattern(RUN1 + RUN2 + RUN3, 23);
    let book = pattern(BOOK, 29);
    let pins = pattern(PINS, 31);
    assert_eq!(data.len() + book.len() + pins.len(), 651_616);
    let variants = [fill::<0>, fill::<1>, fill::<2>];
    for (i, variant) in variants.iter().enumerate() {
        let mut dst = vec![POISON; COMMON + A[i]];
        variant(&mut dst, &pins, &book, &data);
        verify(i, &dst, &pins, &book, &data);
    }

    const N: usize = 240;
    const BLOCKS: usize = 18;
    const ORDER: [[usize; 3]; 6] = [
        [0, 1, 2],
        [2, 1, 0],
        [1, 2, 0],
        [0, 2, 1],
        [2, 0, 1],
        [1, 0, 2],
    ];
    let mut dst = vec![POISON; 3 * MAX];
    let mut stats = [[0.0; BLOCKS]; 3];
    for round in 0..=BLOCKS {
        // Discard one full block per case. Then balance all six orders three times.
        for index in ORDER[round % ORDER.len()] {
            let variant = variants[index];
            let start = Instant::now();
            for k in 0..N {
                let out = &mut dst[(k % 3) * MAX..][..COMMON + A[index]];
                variant(
                    black_box(out),
                    black_box(&pins),
                    black_box(&book),
                    black_box(&data),
                );
                black_box(&out);
            }
            let nanos = start.elapsed().as_secs_f64() * 1e9 / N as f64;
            if round != 0 {
                stats[index][round - 1] = nanos;
            }
        }
    }
    for (case, mut samples) in stats.into_iter().enumerate() {
        let name = ["vertical", "folded", "coalesced"][case];
        println!("{name} block_means_ns={samples:.1?}");
        samples.sort_by(f64::total_cmp);
        let median = (samples[BLOCKS / 2 - 1] + samples[BLOCKS / 2]) / 2.0;
        println!("{name} median_ns={median:.1}");
    }

    // Warm dirty-bitset delta pack benchmark (worst-case 33% = 666 dirty glyphs vs full 651,616 B).
    let total_glyphs = (RUN1 + RUN2 + RUN3) / MASK;
    let mut bitset = vec![0u64; total_glyphs.div_ceil(64)];
    for slot in (total_glyphs - 666)..total_glyphs {
        bitset[slot / 64] |= 1u64 << (slot % 64);
    }
    let mut ring = vec![0u8; RUN3];
    let mut descs = Vec::with_capacity(666);
    let warm_bytes = fill_warm_dirty(&mut ring, &mut descs, &bitset, &data);
    let mut warm_samples = [0.0; BLOCKS];
    for round in 0..=BLOCKS {
        let start = Instant::now();
        for _ in 0..N {
            let n = fill_warm_dirty(
                black_box(&mut ring),
                black_box(&mut descs),
                black_box(&bitset),
                black_box(&data),
            );
            black_box(n);
        }
        let nanos = start.elapsed().as_secs_f64() * 1e9 / N as f64;
        if round != 0 {
            warm_samples[round - 1] = nanos;
        }
    }
    warm_samples.sort_by(f64::total_cmp);
    let warm_median = (warm_samples[BLOCKS / 2 - 1] + warm_samples[BLOCKS / 2]) / 2.0;
    let byte_cut_pct = (1.0 - warm_bytes as f64 / 651_616.0) * 100.0;
    println!(
        "warm_dirty_delta bytes={warm_bytes}/651616 (-{byte_cut_pct:.2}%) median_ns={warm_median:.1}"
    );
}

#[test]
fn captured_packing_blocks() {
    // The output rounds each block and the independently computed median to 0.1 ns.
    let mut lines = include_str!("../../packing.txt").lines();
    let report = include_str!("../../packing.md").replace(',', "");
    let (mut vs_vertical, mut vs_joined) = (0, 0);
    for process in 1..=4 {
        assert_eq!(lines.next().unwrap(), format!("process={process}"));
        let mut samples = [[0.0; 18]; 3];
        for (i, name) in ["vertical", "folded", "coalesced"].iter().enumerate() {
            let values = lines
                .next()
                .unwrap()
                .strip_prefix(&format!("{name} block_means_ns=["))
                .unwrap()
                .strip_suffix(']')
                .unwrap();
            let mut block = values.split(", ");
            for value in &mut samples[i] {
                *value = block.next().unwrap().parse::<f64>().unwrap();
                assert!(value.is_finite() && *value > 0.0);
            }
            assert!(block.next().is_none());
            let mut sorted = samples[i];
            sorted.sort_by(f64::total_cmp);
            let median = lines
                .next()
                .unwrap()
                .strip_prefix(&format!("{name} median_ns="))
                .unwrap();
            let delta = median.parse::<f64>().unwrap() - (sorted[8] + sorted[9]) / 2.0;
            assert!(delta.abs() <= 0.101);
            assert!(report.contains(&format!("| {median} |")));
        }
        let [vertical, folded, joined] = samples;
        for ((v, f), j) in vertical.into_iter().zip(folded).zip(joined) {
            vs_vertical += usize::from(f < v);
            vs_joined += usize::from(f < j);
        }
    }
    assert_eq!((vs_vertical, vs_joined), (68, 71));
}

#[test]
fn all_three_full_payload_variants_match_oracle() {
    let data = pattern(RUN1 + RUN2 + RUN3, 23);
    let book = pattern(BOOK, 29);
    let pins = pattern(PINS, 31);
    for (i, variant) in [fill::<0>, fill::<1>, fill::<2>].into_iter().enumerate() {
        let mut dst = vec![POISON; COMMON + A[i]];
        variant(&mut dst, &pins, &book, &data);
        verify(i, &dst, &pins, &book, &data);
    }
}

#[test]
fn warm_dirty_bitset_pack_cuts_bytes_over_70_pct_with_bit_exact_delta() {
    let data = pattern(RUN1 + RUN2 + RUN3, 23);
    let total_glyphs = (RUN1 + RUN2 + RUN3) / MASK;
    assert_eq!(total_glyphs, 2015);
    let mut bitset = vec![0u64; total_glyphs.div_ceil(64)];
    // Mark all 666 Run-3 glyphs dirty (heavy 33% frame churn; typical is <=15%).
    for slot in (total_glyphs - 666)..total_glyphs {
        bitset[slot / 64] |= 1u64 << (slot % 64);
    }
    let mut ring = vec![0u8; RUN3];
    let mut descs = Vec::new();
    let written = fill_warm_dirty(&mut ring, &mut descs, &bitset, &data);
    assert_eq!(descs.len(), 666);
    assert_eq!(written, 666 * MASK);
    let cut_pct = (1.0 - written as f64 / 651_616.0) * 100.0;
    assert!(cut_pct >= 70.5, "expected >=70.5% byte cut, got {cut_pct:.2}%");
    // Reconstruct resident atlas from delta descriptors and assert bit-exact parity.
    let mut atlas_slots = vec![0u8; data.len()];
    for d in &descs {
        let s = d.slot as usize * MASK;
        let r = d.ring_offset as usize;
        atlas_slots[s..s + MASK].copy_from_slice(&ring[r..r + MASK]);
    }
    assert_eq!(
        &atlas_slots[(total_glyphs - 666) * MASK..],
        &data[(total_glyphs - 666) * MASK..]
    );
}
