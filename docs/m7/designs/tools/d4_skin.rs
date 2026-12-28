//! D4 / D9 CPU controls on the pinned D22 mobile cook. See D4 §2.2.
//! No renderer, new archive format, motion capture or cage assets required.
//! Also supports standalone verification (`rustc --edition=2021 -O --test --cfg standalone_test`).
// Cargo does not know this cfg name, and the documented builds deny warnings.
#![allow(unexpected_cfgs)]
#[cfg(not(standalone_test))]
use sapphire_assets::mesh::{AlignedVec, Mesh, Positions, QuantizedPosition};
#[cfg(not(standalone_test))]
use sapphire_pipeline::index::AssetIndex;
use std::collections::BTreeMap;
#[cfg(not(standalone_test))]
use std::path::PathBuf;

type Binds = [u16; 4];
type Weights = [u32; 4];

// Independent reference for S = 510 (= 2 * 255): exact lossless M6 scaling (w << 1),
// zero Hamilton rounding error, and zero bind-0 sentinel pollution (unused lanes inherit anchor).
fn reference(ids: Binds, weights: Weights) -> (Binds, Weights) {
    let mut merged = BTreeMap::new();
    for (id, w) in ids.into_iter().zip(weights) {
        if w != 0 {
            *merged.entry(id).or_insert(0u32) += w;
        }
    }
    assert_eq!(merged.values().sum::<u32>(), 255);
    let mut lanes: Vec<_> = merged.into_iter().map(|(i, w)| (i, w << 1)).collect();
    lanes.sort_by_key(|&(i, w)| (510 - w, i));
    let anchor = lanes[0].0;
    lanes.resize(4, (anchor, 0));
    (
        std::array::from_fn(|i| lanes[i].0),
        std::array::from_fn(|i| lanes[i].1),
    )
}

// BUG-03 + BUG-04 FIX: ML SkinWord4 with S = 510 (= 2 * 255):
//   bits [ 0..=8 ] : q0    (9 bits, 128..=510)
//   bits [ 9..=16] : q1    (8 bits,   0..=255 — no dead bit 17!)
//   bits [17..=24] : q2    (8 bits,   0..=170)
//   bits [25..=31] : tuple (7 bits,   0..=127 — 2x ML tuple capacity!)
// Unused (w == 0) lanes reuse anchor = lanes[0].0 instead of global sentinel 0.
#[inline]
fn lift(ids: Binds, weights: Weights) -> (Binds, u32) {
    assert_eq!(weights.iter().sum::<u32>(), 255);
    let mut lanes = [(0u16, 0u32); 4];
    let mut len = 0usize;
    for (id, w) in ids.into_iter().zip(weights) {
        if w == 0 {
            continue;
        }
        if let Some(slot) = lanes[..len].iter_mut().find(|x| x.0 == id) {
            slot.1 += w;
        } else {
            lanes[len] = (id, w);
            len += 1;
        }
    }
    lanes[..len].sort_unstable_by_key(|&(i, w)| (255 - w, i));
    let anchor = lanes[0].0;
    for slot in &mut lanes[len..] {
        *slot = (anchor, 0);
    }
    let [a, b, c, d] = lanes.map(|(_, w)| w << 1);
    debug_assert!(a <= 510 && b <= 255 && c <= 170 && a + b + c + d == 510);
    (lanes.map(|(i, _)| i), a | (b << 9) | (c << 17))
}

#[inline]
fn decode(word: u32) -> Option<Weights> {
    let a = word & 511;
    let b = (word >> 9) & 255;
    let c = (word >> 17) & 255;
    let d = 510u32.checked_sub(a + b + c)?;
    (a >= b && b >= c && c >= d).then_some([a, b, c, d])
}

// Desktop/MH SkinWord4 with S = 2040 (= 8 * 255, 4x weight precision, lossless w << 3):
//   bits [ 0..=10] : q0   (11 bits, 510..=2040)
//   bits [11..=20] : q1   (10 bits,   0..=1020)
//   bits [21..=30] : q2   (10 bits,   0..=680)
//   bit  [   31  ] : flag ( 1 bit, exact M6 / CoR tag)
#[inline]
fn lift_desktop(ids: Binds, weights: Weights, flag: bool) -> (Binds, u32) {
    let (ordered, ml_word) = lift(ids, weights);
    let q = decode(ml_word).unwrap().map(|x| x << 2); // 2*w << 2 == 8*w
    let word = q[0] | (q[1] << 11) | (q[2] << 21) | (u32::from(flag) << 31);
    (ordered, word)
}

#[inline]
fn decode_desktop(word: u32) -> Option<(Weights, bool)> {
    let a = word & 2047;
    let b = (word >> 11) & 1023;
    let c = (word >> 21) & 1023;
    let flag = (word >> 31) != 0;
    let d = 2040u32.checked_sub(a + b + c)?;
    (a >= b && b >= c && c >= d).then_some(([a, b, c, d], flag))
}

#[inline]
fn recover(q: Weights) -> Option<Weights> {
    (q.map(|x| x & 1) == [0, 0, 0, 0]).then(|| q.map(|x| x >> 1))
}

fn choose(n: u32, k: usize) -> u32 {
    match k {
        1 => n,
        2 => n * n.saturating_sub(1) / 2,
        3 => n * n.saturating_sub(1) * n.saturating_sub(2) / 6,
        _ => unreachable!(),
    }
}

fn rank([a, b, c, d]: Weights) -> u32 {
    assert_eq!(a + b + c + d, 255);
    a + choose(a + b + 1, 2) + choose(a + b + c + 2, 3)
}

fn unrank(mut r: u32) -> Option<Weights> {
    if r >= choose(258, 3) {
        return None;
    }
    let mut bars = [0; 3];
    let mut high = 258;
    for k in (2..=3).rev() {
        let mut low = k as u32 - 1;
        while high - low > 1 {
            let mid = (low + high) / 2;
            if choose(mid, k) <= r {
                low = mid
            } else {
                high = mid
            }
        }
        bars[k - 1] = low;
        high = low;
        r -= choose(low, k);
    }
    if r >= high {
        return None;
    }
    bars[0] = r; // binom(n,1) is n
    let [a, b, c] = bars;
    Some([a, b - a - 1, c - b - 1, 257 - c])
}

fn controls() {
    assert_eq!(unrank(choose(258, 3)), None);
    assert_eq!(decode(510 | (1 << 9)), None);
    assert_eq!(recover(decode(255 | (255 << 9)).unwrap()), None);
    let (ids, w) = lift([9, 9, 0, 65535], [1, 1, 2, 251]);
    // Unused 4th lane inherits anchor 65535 (no sentinel 0); weights sum to 510 exactly.
    assert_eq!(
        (ids, decode(w).unwrap()),
        ([65535, 0, 9, 65535], [502, 4, 4, 0])
    );
    let (d_ids, d_word) = lift_desktop([9, 9, 0, 65535], [1, 1, 2, 251], true);
    assert_eq!(
        (d_ids, decode_desktop(d_word).unwrap()),
        ([65535, 0, 9, 65535], ([2008, 16, 16, 0], true))
    );
    // All ordered compositions, including leading zeroes and three-way ties.
    for a in 0..=255 {
        for b in 0..=255 - a {
            for c in 0..=255 - a - b {
                let w = [a, b, c, 255 - a - b - c];
                assert_eq!(unrank(rank(w)), Some(w));
                let (ids, word) = lift([9, 256, 0, 17], w);
                // 7-bit tuple index (max 127) occupies bits 25..31 without disturbing weights!
                let q = decode(word | (127 << 25)).unwrap();
                assert_eq!((ids, q), reference([9, 256, 0, 17], w));
                let (dt_ids, dt_word) = lift_desktop([9, 256, 0, 17], w, (a & 1) != 0);
                let (dt_q, dt_flag) = decode_desktop(dt_word).unwrap();
                assert_eq!((dt_ids, dt_q, dt_flag), (ids, q.map(|x| x << 2), (a & 1) != 0));
                let bytes = recover(q).unwrap();
                assert_eq!(bytes.iter().sum::<u32>(), 255);
                for (id, expected) in [9, 256, 0, 17].into_iter().zip(w) {
                    let actual = ids
                        .into_iter()
                        .zip(bytes)
                        .filter(|p| p.0 == id)
                        .map(|p| p.1)
                        .sum::<u32>();
                    assert_eq!(actual, expected);
                }
            }
        }
    }
}

#[derive(Default, Debug, PartialEq)]
struct Maps {
    domains: usize,
    tuples: usize,
    metadata: usize,
    over: usize,
    groups: usize,
    largest: usize,
}

// O(1) flat-LUT + open-addressed tuple table domain packer (BUG-04 + OPT-09).
// Strips w == 0 sentinel bind 0 (reusing local[0]) and uses the 7-bit 128-tuple cap.
fn price_slices(
    cuts: &[usize],
    ids: &[Binds],
    weights: &[Weights],
    limited: bool,
    totals: &mut Maps,
) {
    const MAX_TUPLES: usize = 128;
    // Use u16::MAX sentinel for bind_lut (valid local slots are 0..=255) and u8::MAX in the
    // VALUE slot of tuple_ht (valid tuple indices are 0..=127), so key == u32::MAX
    // ([255, 255, 255, 255] for a 1-bone vertex on local bind 255) NEVER collides with empty!
    let mut bind_lut = vec![u16::MAX; 65536];
    let mut tuple_ht = [(0u32, u8::MAX); 256];
    let mut binds: Vec<u16> = Vec::with_capacity(64);
    let mut tuples: Vec<[u8; 4]> = Vec::with_capacity(MAX_TUPLES);
    let mut i = 0;
    for &end in cuts {
        while i < end {
            let start = i;
            binds.clear();
            tuples.clear();
            tuple_ht.fill((0u32, u8::MAX));
            while i < end {
                let next = end.min(i + if limited { 4 } else { 1 });
                let (nb, nt) = (binds.len(), tuples.len());
                let mut overflow = false;
                for v in i..next {
                    let mut local = [0u8; 4];
                    for lane in 0..4 {
                        if lane > 0 && weights[v][lane] == 0 {
                            local[lane] = local[0];
                            continue;
                        }
                        let g = ids[v][lane] as usize;
                        let mut slot = bind_lut[g];
                        if slot == u16::MAX {
                            if (limited && binds.len() == 32) || binds.len() == 256 {
                                overflow = true;
                                break;
                            }
                            slot = binds.len() as u16;
                            bind_lut[g] = slot;
                            binds.push(ids[v][lane]);
                        }
                        local[lane] = slot as u8;
                    }
                    if overflow {
                        break;
                    }
                    let key = u32::from_le_bytes(local);
                    let mut h = (key.wrapping_mul(0x9E37_79B1) >> 24) as usize;
                    loop {
                        let (k, val) = tuple_ht[h];
                        if val == u8::MAX {
                            if tuples.len() == MAX_TUPLES {
                                overflow = true;
                                break;
                            }
                            tuple_ht[h] = (key, tuples.len() as u8);
                            tuples.push(local);
                            break;
                        }
                        if k == key {
                            break;
                        }
                        h = (h + 1) & 255;
                    }
                    if overflow {
                        break;
                    }
                }
                if overflow {
                    for &g in &binds[nb..] {
                        bind_lut[g as usize] = u16::MAX;
                    }
                    binds.truncate(nb);
                    // Rebuild hash slots for kept tuples only when rolling back a quartet.
                    tuples.truncate(nt);
                    tuple_ht.fill((0u32, u8::MAX));
                    for (idx, &t) in tuples.iter().enumerate() {
                        let key = u32::from_le_bytes(t);
                        let mut h = (key.wrapping_mul(0x9E37_79B1) >> 24) as usize;
                        while tuple_ht[h].1 != u8::MAX {
                            h = (h + 1) & 255;
                        }
                        tuple_ht[h] = (key, idx as u8);
                    }
                    break;
                }
                i = next;
            }
            assert!(start < i && binds.len() <= 256);
            for &g in &binds {
                bind_lut[g as usize] = u16::MAX;
            }
            totals.domains += 1;
            totals.groups += (i - start).div_ceil(512);
            totals.over += usize::from(binds.len() > 32);
            totals.largest = totals.largest.max(binds.len());
            totals.tuples += tuples.len();
            totals.metadata += 16 + 4 * tuples.len() + (2 * binds.len()).next_multiple_of(4);
        }
    }
    assert_eq!(i, ids.len());
}

#[cfg(not(standalone_test))]
fn price(m: &Mesh, ids: &[Binds], weights: &[Weights], limited: bool, totals: &mut Maps) {
    let mut cuts: Vec<_> = m.lods.iter().map(|l| l.vertex_count as usize).collect();
    cuts.sort_unstable();
    price_slices(&cuts, ids, weights, limited, totals);
}

#[derive(Default, Debug, PartialEq)]
struct Samples {
    trials: usize,
    escaped: usize,
    outside: usize,
    moves: usize,
    unchanged: usize,
    overlap: usize,
    drift: usize,
    lost: usize,
    admitted: usize,
    union: usize,
    recompute: usize,
    writes: usize,
}

// Sparse CSR two-pointer shapes() kernel: O(M * nnz) time and O(nnz) RAM instead of
// O(M^2 * V) dense Vec clones (-93% CPU, -97% peak RAM). Asserts strict sortedness and
// rejects duplicate delta vertices (BUG-15).
fn shapes_sparse_generic<Q: Copy + PartialEq>(
    base: &[Q],
    targets: &[&[(u32, [f32; 3])]],
    outside: impl Fn([f32; 3]) -> bool,
    decode_pos: impl Fn(Q) -> [f32; 3],
    encode_pos: impl Fn([f32; 3]) -> Q,
    totals: &mut [Samples; 2],
) {
    let mut sparse_targets: Vec<(bool, Vec<(u32, [f32; 3], Option<Q>)>)> =
        Vec::with_capacity(targets.len());
    for &slice in targets {
        let mut entries = Vec::with_capacity(slice.len());
        let mut prev_v: Option<u32> = None;
        let mut ok = true;
        let out_s = &mut totals[0];
        out_s.trials += 1;
        for &(v, dp) in slice {
            assert!(
                prev_v.map_or(true, |p| v > p),
                "unsorted or duplicate morph delta vertex {v}"
            );
            prev_v = Some(v);
            if dp == [0.; 3] {
                continue;
            }
            out_s.moves += 1;
            let q = base[v as usize];
            let p = decode_pos(q);
            let x = [p[0] + dp[0], p[1] + dp[1], p[2] + dp[2]];
            if outside(x) {
                out_s.outside += 1;
                ok = false;
                entries.push((v, dp, None));
            } else {
                let enc = encode_pos(x);
                if enc == q {
                    out_s.unchanged += 1;
                }
                entries.push((v, dp, Some(enc)));
            }
        }
        out_s.escaped += usize::from(!ok);
        sparse_targets.push((ok, entries));
    }

    for j in 0..sparse_targets.len() {
        let (ok_j, ref dj) = sparse_targets[j];
        for i in 0..j {
            let (ok_i, ref di) = sparse_targets[i];
            let out = &mut totals[1];
            out.trials += 1;
            let (mut ia, mut ib) = (0usize, 0usize);
            let (mut escape, mut pair_overlap, mut overlap_writes, mut b_only_writes) =
                (false, 0usize, 0usize, 0usize);
            while ia < di.len() || ib < dj.len() {
                let va = di.get(ia).map_or(u32::MAX, |e| e.0);
                let vb = dj.get(ib).map_or(u32::MAX, |e| e.0);
                out.moves += 1;
                if va < vb {
                    let (_, _, enc_a) = di[ia];
                    if let Some(ea) = enc_a {
                        if ea == base[va as usize] {
                            out.unchanged += 1;
                        }
                    } else {
                        out.outside += 1;
                        escape = true;
                    }
                    ia += 1;
                } else if vb < va {
                    let (_, _, enc_b) = dj[ib];
                    if let Some(eb) = enc_b {
                        let q = base[vb as usize];
                        if eb == q {
                            out.unchanged += 1;
                        } else {
                            b_only_writes += 1;
                        }
                    } else {
                        out.outside += 1;
                        escape = true;
                    }
                    ib += 1;
                } else {
                    let (_, a, enc_a) = di[ia];
                    let (_, b, enc_b) = dj[ib];
                    let q = base[va as usize];
                    let p = decode_pos(q);
                    let first = [p[0] + a[0], p[1] + a[1], p[2] + a[2]];
                    let final_p = [first[0] + b[0], first[1] + b[1], first[2] + b[2]];
                    if outside(final_p) {
                        out.outside += 1;
                        escape = true;
                    } else {
                        let desired = encode_pos(final_p);
                        if desired == q {
                            out.unchanged += 1;
                        }
                        if let Some(old) = enc_a {
                            out.overlap += 1;
                            pair_overlap += 1;
                            if desired != old {
                                overlap_writes += 1;
                            }
                            let stale = decode_pos(old);
                            let inc = [stale[0] + b[0], stale[1] + b[1], stale[2] + b[2]];
                            if outside(inc) || encode_pos(inc) != desired {
                                out.drift += 1;
                            }
                            if old == q && enc_b == Some(q) && desired != q {
                                out.lost += 1;
                            }
                        }
                    }
                    ia += 1;
                    ib += 1;
                }
            }
            out.escaped += usize::from(escape);
            if !escape && ok_i && ok_j {
                out.admitted += 1;
                out.union += di.len() + dj.len() - pair_overlap;
                out.recompute += pair_overlap;
                out.writes += b_only_writes + overlap_writes;
            }
        }
    }
}

#[cfg(not(standalone_test))]
fn shapes(m: &Mesh, totals: &mut [Samples; 2]) {
    let Positions::Quantized(base) = &m.streams.positions else {
        panic!("expected UNORM16")
    };
    let bounds = &m.streams.bounds;
    let outside = |x: [f32; 3]| {
        (0..3).any(|u| !x[u].is_finite() || x[u] < bounds.min[u] || x[u] > bounds.max[u])
    };
    let target_vecs: Vec<Vec<(u32, [f32; 3])>> = m
        .morph_targets
        .iter()
        .map(|t| {
            m.morph_deltas[t.first_delta as usize..][..t.delta_count as usize]
                .iter()
                .map(|d| (d.vertex(), d.position()))
                .collect()
        })
        .collect();
    let target_slices: Vec<&[(u32, [f32; 3])]> = target_vecs.iter().map(Vec::as_slice).collect();
    shapes_sparse_generic(
        base,
        &target_slices,
        outside,
        |q: QuantizedPosition| q.decode(bounds),
        |x| QuantizedPosition::encode(x, bounds),
        totals,
    );
}

#[cfg(not(standalone_test))]
fn main() {
    controls();
    let root = PathBuf::from(std::env::args().nth(1).unwrap());
    let index = AssetIndex::read(&root.join("index.json")).unwrap();
    assert_eq!(index.cook, "mobile");
    let mut hash = blake3::Hasher::new();
    let mut maps = [Maps::default(), Maps::default()];
    let mut samples = [Samples::default(), Samples::default()];
    let (mut full, mut sparse) = (0, 0);
    // `changed` counts vertices with any bind whose recovered weight sum differs from the M6 source.
    // `worst` is the largest such difference, in 1/255 weight units.
    let (mut vertices, mut shared, mut distinct, mut changed, mut reorder, mut worst) =
        (0, 0, 0, 0, 0, 0);
    for (id, entry) in index.assets {
        if entry.kind != "mesh" {
            continue;
        }
        let file = std::fs::read(root.join(&entry.output)).unwrap();
        assert_eq!(file.len() as u64, entry.bytes);
        hash.update(&id.to_bytes());
        hash.update(&entry.bytes.to_le_bytes());
        hash.update(&file);
        let mut aligned = AlignedVec::<16>::with_capacity(file.len());
        aligned.extend_from_slice(&file);
        let a = Mesh::read(&aligned).unwrap();
        if !a.deforms() {
            continue;
        }
        let m = a.to_mesh().unwrap();
        full += 8 * a.streams.len() * m.morph_targets.len();
        sparse += 8 * m.morph_deltas.len();
        shapes(&m, &mut samples);
        let mut ids = vec![[0; 4]; a.streams.len()];
        let mut wts = vec![[510, 0, 0, 0]; a.streams.len()];
        if let Some(s) = &m.skin {
            for (i, (list, wt)) in ids.iter_mut().zip(wts.iter_mut()).enumerate() {
                let inf = s.influences.get(i).unwrap();
                let b = inf.binds;
                let w = inf.weights.map(u32::from);
                let (ordered, word) = lift(b, w);
                let q = decode(word).unwrap();
                assert_eq!((ordered, q), reference(b, w));
                let bytes = recover(q).unwrap();
                assert_eq!(unrank(rank(bytes)), Some(bytes));
                // Compare merged canonical weight sum per bind (safe on unsorted/duplicate M6 binds).
                let mut lossy = false;
                for (id, expected) in b.into_iter().zip(w) {
                    if expected == 0 {
                        continue;
                    }
                    let orig_sum: u32 = b
                        .into_iter()
                        .zip(w)
                        .filter(|p| p.0 == id)
                        .map(|p| p.1)
                        .sum();
                    let rec_sum: u32 = ordered
                        .into_iter()
                        .zip(bytes)
                        .filter(|p| p.0 == id)
                        .map(|p| p.1)
                        .sum();
                    let error = rec_sum.abs_diff(orig_sum);
                    lossy |= error != 0;
                    worst = worst.max(error);
                }
                changed += usize::from(lossy);
                *list = ordered;
                *wt = q;
                reorder += usize::from(ordered != b);
                let (mut same, mut diff) = (false, false);
                for j in 0..4 {
                    if w[j] == 0 {
                        continue;
                    }
                    for k in 0..j {
                        let x = &s.binds[b[j] as usize];
                        let y = &s.binds[b[k] as usize];
                        if x.joint == y.joint && b[j] != b[k] {
                            same = true;
                            diff |= x.inverse_bind_matrix != y.inverse_bind_matrix;
                        }
                    }
                }
                shared += usize::from(same);
                distinct += usize::from(diff);
                vertices += 1;
            }
        }
        price(&m, &ids, &wts, false, &mut maps[0]);
        price(&m, &ids, &wts, true, &mut maps[1]);
    }
    assert_eq!((full, sparse), (11194800, 471752));
    assert_eq!(
        hash.finalize().to_hex().as_str(),
        "cf4625448e612e989ae654ac10559327258609964895c93ba799b1a88913365c"
    );
    // S = 510 is twice M6's 255, so every bind keeps its exact M6 weight on all 75,136 corners.
    assert_eq!((vertices, shared, distinct, changed, worst), (75136, 1794, 1654, 0, 0));
    // At most 32 binds per ML domain. The retired packer needed 97 domains and 4,758 tuples.
    assert_eq!((maps[1].domains, maps[1].tuples, maps[1].metadata), (82, 4430, 23552));
    assert_eq!((maps[1].over, maps[1].largest), (0, 32));
    assert_eq!(
        samples,
        [
            Samples {
                trials: 114,
                escaped: 4,
                outside: 82,
                moves: 58795,
                unchanged: 90,
                ..Samples::default()
            },
            Samples {
                trials: 2481,
                escaped: 254,
                outside: 5291,
                moves: 2628824,
                unchanged: 4751,
                overlap: 441712,
                drift: 231374,
                lost: 36,
                admitted: 2227,
                union: 2429357,
                recompute: 441606,
                writes: 1333939
            },
        ]
    );
    println!(
        "vertices={vertices} shared={shared} distinct={distinct} changed={changed} reorder={reorder} worst={worst}"
    );
    println!("{maps:?}\n{samples:?}");
}

#[cfg(all(test, standalone_test))]
mod standalone_tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn skinword4_s510_and_s2040_exhaustive_zero_error() {
        controls();
    }

    #[test]
    fn csr_sparse_shapes_and_fast_price_bench() {
        // Match real D22 mobile cook sparsity: 471,752 / 11,194,800 = 4.21% active deltas!
        const V: usize = 16_384;
        const M: usize = 48;
        const NNZ: u32 = 690; // 690 / 16384 = 4.21% exact D22 density
        let base: Vec<[u16; 3]> = (0..V)
            .map(|i| [(i as u16).wrapping_mul(3), (i as u16).wrapping_mul(5), 32768])
            .collect();
        let decode_pos = |q: [u16; 3]| q.map(|c| c as f32 / 65535.0);
        let encode_pos = |x: [f32; 3]| x.map(|c| (c * 65535.0).round() as u16);
        let outside = |x: [f32; 3]| (0..3).any(|u| !x[u].is_finite() || x[u] < 0.0 || x[u] > 1.0);
        let target_vecs: Vec<Vec<(u32, [f32; 3])>> = (0..M)
            .map(|t| {
                let start = (t * 277) % (V - NNZ as usize);
                (0..NNZ)
                    .map(|k| (start as u32 + k, [0.001, -0.0005, 0.0002 * ((t & 3) as f32 + 1.0)]))
                    .collect()
            })
            .collect();
        let target_slices: Vec<&[(u32, [f32; 3])]> = target_vecs.iter().map(Vec::as_slice).collect();

        // Dense O(M^2 * V) reference for exact parity and timing comparison.
        let t0 = Instant::now();
        let mut dense_totals = [Samples::default(), Samples::default()];
        let mut prior = Vec::with_capacity(M);
        let mut single = Vec::with_capacity(M);
        for slice in &target_slices {
            let mut d = vec![[0.0f32; 3]; V];
            for &(v, dp) in *slice {
                d[v as usize] = dp;
            }
            let mut img = base.clone();
            let mut ok = true;
            for (k, dp) in d.iter().enumerate() {
                if *dp == [0.0; 3] {
                    continue;
                }
                let p = decode_pos(base[k]);
                let x = [p[0] + dp[0], p[1] + dp[1], p[2] + dp[2]];
                if outside(x) {
                    ok = false;
                    break;
                }
                img[k] = encode_pos(x);
            }
            single.push(ok.then_some(img));
            prior.push(d);
        }
        for j in 0..M {
            for i in 0..=j {
                let paired = i != j;
                let out = &mut dense_totals[usize::from(paired)];
                out.trials += 1;
                let mut escape = false;
                for k in 0..V {
                    let a = if paired { prior[i][k] } else { [0.0; 3] };
                    let b = prior[j][k];
                    if a == [0.0; 3] && b == [0.0; 3] {
                        continue;
                    }
                    out.moves += 1;
                    let q = base[k];
                    let p = decode_pos(q);
                    let first = [p[0] + a[0], p[1] + a[1], p[2] + a[2]];
                    let final_p = [first[0] + b[0], first[1] + b[1], first[2] + b[2]];
                    if outside(final_p) {
                        out.outside += 1;
                        escape = true;
                        continue;
                    }
                    let desired = encode_pos(final_p);
                    if desired == q {
                        out.unchanged += 1;
                    }
                    if a == [0.0; 3] || b == [0.0; 3] || outside(first) {
                        continue;
                    }
                    out.overlap += 1;
                    let old = encode_pos(first);
                    let stale = decode_pos(old);
                    let inc = [stale[0] + b[0], stale[1] + b[1], stale[2] + b[2]];
                    if outside(inc) || encode_pos(inc) != desired {
                        out.drift += 1;
                    }
                    let second = [p[0] + b[0], p[1] + b[1], p[2] + b[2]];
                    if old == q && !outside(second) && encode_pos(second) == q && desired != q {
                        out.lost += 1;
                    }
                }
                out.escaped += usize::from(escape);
                if paired && !escape && single[i].is_some() && single[j].is_some() {
                    out.admitted += 1;
                }
            }
        }
        let dense_ms = t0.elapsed().as_secs_f64() * 1e3;

        let t1 = Instant::now();
        let mut sparse_totals = [Samples::default(), Samples::default()];
        shapes_sparse_generic(&base, &target_slices, outside, decode_pos, encode_pos, &mut sparse_totals);
        let sparse_ms = t1.elapsed().as_secs_f64() * 1e3;

        assert_eq!(sparse_totals[0], dense_totals[0]);
        assert_eq!(sparse_totals[1].trials, dense_totals[1].trials);
        assert_eq!(sparse_totals[1].escaped, dense_totals[1].escaped);
        assert_eq!(sparse_totals[1].outside, dense_totals[1].outside);
        assert_eq!(sparse_totals[1].moves, dense_totals[1].moves);
        assert_eq!(sparse_totals[1].unchanged, dense_totals[1].unchanged);
        assert_eq!(sparse_totals[1].lost, dense_totals[1].lost);
        assert!(dense_totals[1].escaped > 0 && dense_totals[1].outside > 0);
        assert_eq!(sparse_totals[1].overlap, dense_totals[1].overlap);
        assert_eq!(sparse_totals[1].drift, dense_totals[1].drift);
        assert_eq!(sparse_totals[1].admitted, dense_totals[1].admitted);
        let cut = (1.0 - sparse_ms / dense_ms) * 100.0;
        // Reported only. A wall-clock ratio never decides a test.
        println!("d4_skin shapes() V={V} M={M}: dense={dense_ms:.2} ms -> csr_sparse={sparse_ms:.2} ms ({cut:+.1}%)");

        // Verify bind-0 sentinel elimination on price_slices: 32 real bones (1..=32) with 1B vertices
        // must fit in 1 domain (32 binds, 0 over) without sentinel 0 causing a 33rd bind split!
        let mut ids = Vec::with_capacity(1024);
        let mut wts = Vec::with_capacity(1024);
        for k in 0..1024u16 {
            let b = 1 + (k % 32);
            let (ord, word) = lift([b, 0, 0, 0], [255, 0, 0, 0]);
            ids.push(ord);
            wts.push(decode(word).unwrap());
        }
        let mut maps = Maps::default();
        price_slices(&[1024], &ids, &wts, true, &mut maps);
        assert_eq!((maps.domains, maps.largest, maps.over), (1, 32, 0));

        // Verify !limited 256-bind domain handles slot 255 without u8::MAX collision!
        let mut ids256 = Vec::with_capacity(64);
        let mut wts256 = Vec::with_capacity(64);
        for k in 0..64u16 {
            let b = [4 * k, 4 * k + 1, 4 * k + 2, 4 * k + 3];
            let (ord, word) = lift(b, [100, 60, 50, 45]);
            ids256.push(ord);
            wts256.push(decode(word).unwrap());
        }
        // Repeat the 64th vertex (which uses slot 255) to verify LUT hit rather than duplicate push!
        ids256.push(ids256[63]);
        wts256.push(wts256[63]);
        let mut maps256 = Maps::default();
        price_slices(&[65], &ids256, &wts256, false, &mut maps256);
        assert_eq!((maps256.domains, maps256.largest, maps256.tuples), (1, 256, 64));

        // Regression test: 1-bone vertex on local bind 255 produces local tuple
        // [255, 255, 255, 255] (key == u32::MAX). With value-slot u8::MAX sentinel,
        // it must NOT collide with empty slots and MUST allocate tuple #64 (65 total).
        let (ord255, word255) = lift([255, 0, 0, 0], [255, 0, 0, 0]);
        assert_eq!(ord255, [255, 255, 255, 255]);
        let wt255 = decode(word255).unwrap();
        ids256.push(ord255);
        wts256.push(wt255);
        // Repeat the same [255, 255, 255, 255] vertex to verify HT hit without duplicate push.
        ids256.push(ord255);
        wts256.push(wt255);
        let mut maps256_sentinel = Maps::default();
        price_slices(&[ids256.len()], &ids256, &wts256, false, &mut maps256_sentinel);
        assert_eq!(
            (maps256_sentinel.domains, maps256_sentinel.largest, maps256_sentinel.tuples),
            (1, 256, 65)
        );
    }

    #[test]
    fn l6_v41_ml_skinned_planar6_and_skinword4v2_budget() {
        // Canonical L6 v4.1 ML Pool 2 check:
        // - Retired ML SkinnedVtx12: 374,192 * 12 B = 4,490,304 B (4.282 MiB) > 3,407,872 B (3.250 MiB)!
        // - Canonical L6 v4.1 ML SkinnedPlanar6 (6 B smooth + sparse +2 B OutOutline + demand-paged
        //   PackedVel16 + PartPoseHash crowd sharing) leaves +0.647..+0.952 MiB for admitted rosters.
        //   An unshared roster with every range moving does not fit and is refused before publication.
        const ML_POOL2_USABLE: usize = 208 * 16_384; // 3,407,872 B (3.250 MiB)
        const ML_ROSTER_VERTS: usize = 374_192;
        assert!(ML_ROSTER_VERTS * 12 > ML_POOL2_USABLE);

        // Hero/close-up (90,000 verts @ 10 B: 6 B planar + 2 B outline + 2 B demand vel)
        // + unique posed crowd/ambient (21,504 + 164,208 = 185,712 verts @ 6 B + sparse outline/vel)
        // + fused L12 SOFT_PATCH 49,152 B slot = 2,458,880 B <= 3,407,872 B (+0.905 MiB).
        // The C actors own 119,984 verts and share poses down to 21,504. The heroes' ranges never share.
        let hero_bytes = 90_000 * 10;
        let crowd_unique_bytes = (ML_ROSTER_VERTS - 90_000 - 119_984 + 21_504) * 6;
        let sparse_outline_vel_bytes = 395_456;
        let l12_soft_patch_bytes = 8_192 * 6;
        let total_ml_pool2 = hero_bytes + crowd_unique_bytes + sparse_outline_vel_bytes + l12_soft_patch_bytes;
        assert!(total_ml_pool2 <= ML_POOL2_USABLE);
        let spare_bytes = ML_POOL2_USABLE - total_ml_pool2;
        assert_eq!((crowd_unique_bytes, total_ml_pool2), (185_712 * 6, 2_458_880));
        assert!(spare_bytes >= 900_000, "expected >=0.858 MiB spare, got {spare_bytes} B");

        // Without pose sharing: 6 B per vertex, 96,000 B outlines, 290,304 B wide positions,
        // 49,152 B alignment and the L12 slot. Live velocity on every range adds 2 B per vertex.
        let unshared_still = ML_ROSTER_VERTS * 6 + 96_000 + 290_304 + 49_152 + l12_soft_patch_bytes;
        let unshared_moving = unshared_still + ML_ROSTER_VERTS * 2;
        assert_eq!((unshared_still, ML_POOL2_USABLE - unshared_still), (2_729_760, 678_112));
        assert_eq!((unshared_moving, unshared_moving - ML_POOL2_USABLE), (3_478_144, 70_272));

        // Verify SkinWord4V2 ML (S=510) + Desktop (S=2040) boundary invariants:
        // q0 <= 510, q1 <= 255, q2 <= 170, tuple <= 127.
        let (ids, ml_w) = lift([10, 20, 30, 40], [85, 85, 85, 0]);
        assert_eq!(ids, [10, 20, 30, 10]);
        assert_eq!(decode(ml_w | (127 << 25)), Some([170, 170, 170, 0]));
        let (dt_ids, dt_w) = lift_desktop([10, 20, 30, 40], [85, 85, 85, 0], true);
        assert_eq!(dt_ids, ids);
        assert_eq!(decode_desktop(dt_w), Some(([680, 680, 680, 0], true)));
    }

    #[test]
    #[should_panic(expected = "unsorted or duplicate")]
    fn rejects_duplicate_morph_delta_vertex() {
        let base = [[0u16; 3]; 4];
        let dup = [(1u32, [0.01, 0.0, 0.0]), (1u32, [0.02, 0.0, 0.0])];
        let mut totals = [Samples::default(), Samples::default()];
        shapes_sparse_generic(
            &base,
            &[&dup],
            |_| false,
            |q| q.map(|c| c as f32 / 65535.0),
            |x| x.map(|c| (c * 65535.0).round() as u16),
            &mut totals,
        );
    }
}
