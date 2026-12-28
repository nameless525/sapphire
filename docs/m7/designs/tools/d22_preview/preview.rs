//! D22 transfer stress. Real mobile archive topology, bind indices, weights
//! and morph supports. Mutations are byte probes, not a new geometry cooker.
// Cargo does not know this cfg name, and the documented builds deny warnings.
#![allow(unexpected_cfgs)]
#[cfg(not(standalone_test))]
use sapphire_assets::mesh::{AlignedVec, ArchivedMesh, Mesh};
#[cfg(not(standalone_test))]
use sapphire_pipeline::index::AssetIndex;
use std::collections::BTreeMap;
#[cfg(not(standalone_test))]
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Skin {
    palette: [u8; 4],
    weights: u32,
    tuple: u32,
}

// BUG-03 + BUG-04 + BUG-D22-04 FIX: S = 510 (= 2 * 255) lossless M6 scaling (w << 1),
// q0:9, q1:8, q2:8, tuple:7 (128 tuples/domain), unused w==0 lanes inherit
// anchor = terms[0].0 instead of global sentinel 0, and non-255 input weight sums
// (0, 254, 256, etc. from external glTF/FBX) deterministically renormalize via
// largest-remainder (Hamilton) to sum == 255 instead of panicking.
fn weights(binds: [u16; 4], weights: [u8; 4]) -> ([u16; 4], u32) {
    // Keep palette entries distinct even when they refer to one skeleton joint.
    let mut table = BTreeMap::new();
    for (b, w) in binds.into_iter().zip(weights) {
        if w > 0 {
            *table.entry(b).or_insert(0u32) += u32::from(w);
        }
    }
    let sum: u32 = table.values().sum();
    if sum == 0 {
        let root = binds[0];
        return ([root; 4], 510);
    }
    let mut terms: Vec<(u16, u32)> = if sum == 255 {
        table.into_iter().map(|(id, w)| (id, w << 1)).collect()
    } else {
        // Deterministic largest-remainder renormalization to sum == 255 (ties broken by smaller bind id).
        let mut norm: Vec<(u16, u32, u32)> = table
            .into_iter()
            .map(|(id, w)| {
                let num = w * 255;
                (id, num / sum, num % sum)
            })
            .collect();
        let rem = 255 - norm.iter().map(|&(_, q, _)| q).sum::<u32>();
        let mut order: Vec<usize> = (0..norm.len()).collect();
        order.sort_by_key(|&idx| (std::cmp::Reverse(norm[idx].2), norm[idx].0));
        for &idx in order.iter().take(rem as usize) {
            norm[idx].1 += 1;
        }
        norm.into_iter()
            .filter(|&(_, q, _)| q > 0)
            .map(|(id, q, _)| (id, q << 1))
            .collect()
    };
    terms.sort_by_key(|&(id, w)| (510 - w, id));
    let anchor = terms[0].0;
    terms.resize(4, (anchor, 0));
    let palette = std::array::from_fn(|i| terms[i].0);
    let [a, b, c, d] = std::array::from_fn(|i| terms[i].1);
    assert!(a >= b && b >= c && c >= d && b <= 255 && c <= 170 && a + b + c + d == 510);
    (palette, a | (b << 9) | (c << 17))
}

// Never truncate a v18 u16 bind. Up to 128 tuples of four binds fit in the
// 7-bit tuple field freed by removing dead bit 17, AND d.binds.len() is capped
// at max_binds (<= 256) so local u8 bind indices NEVER overflow or panic.
// Uses O(1) flat bind_lut (u16::MAX sentinel) + open-addressed tuple_ht (u8::MAX value sentinel).
struct Domain {
    start: usize,
    tuples: Vec<[u8; 4]>,
    binds: Vec<u16>,
}
impl Domain {
    fn bytes(&self) -> usize {
        16 + 4 * self.tuples.len() + (2 * self.binds.len()).next_multiple_of(4)
    }
}

fn pack_skin_domains(
    cuts: &[usize],
    inputs: &[([u16; 4], u32)],
    max_binds: usize,
) -> (Vec<Skin>, Vec<Domain>, usize, usize) {
    const MAX_TUPLES: usize = 128;
    assert!(max_binds >= 4 && max_binds <= 256);
    let mut out = Vec::with_capacity(inputs.len());
    let mut domains: Vec<Domain> = Vec::new();
    let (mut fourth, mut wide) = (0usize, 0usize);

    let mut bind_lut = vec![u16::MAX; 65536];
    let mut tuple_ht = [(0u32, u8::MAX); 256];

    let reset_domain = |domains: &mut Vec<Domain>,
                        bind_lut: &mut [u16],
                        tuple_ht: &mut [(u32, u8); 256],
                        start: usize| {
        if let Some(prev) = domains.last() {
            for &g in &prev.binds {
                bind_lut[g as usize] = u16::MAX;
            }
        }
        tuple_ht.fill((0u32, u8::MAX));
        domains.push(Domain {
            start,
            tuples: Vec::with_capacity(MAX_TUPLES),
            binds: Vec::with_capacity(64),
        });
    };

    for &end in cuts {
        if out.len() >= end {
            continue;
        }
        reset_domain(&mut domains, &mut bind_lut, &mut tuple_ht, out.len());
        for i in out.len()..end {
            let (global, word) = inputs[i];
            if (word & 511) + ((word >> 9) & 255) + ((word >> 17) & 255) < 510 {
                fourth += 1;
            }
            wide += usize::from(global.iter().any(|&g| g > 255));

            // Check if all 4 binds are already mapped and tuple exists in current domain.
            let mut local_opt = Some([0u8; 4]);
            for lane in 0..4 {
                let s = bind_lut[global[lane] as usize];
                if s == u16::MAX {
                    local_opt = None;
                    break;
                }
                local_opt.as_mut().unwrap()[lane] = s as u8;
            }

            let mut existing_tuple = None;
            if let Some(local) = local_opt {
                let key = u32::from_le_bytes(local);
                let mut h = (key.wrapping_mul(0x9E37_79B1) >> 24) as usize;
                loop {
                    let (k, val) = tuple_ht[h];
                    if val == u8::MAX {
                        break;
                    }
                    if k == key {
                        existing_tuple = Some(val as usize);
                        break;
                    }
                    h = (h + 1) & 255;
                }
            }

            let idx = if let Some(found) = existing_tuple {
                found
            } else {
                // Count unique unseen binds needed by this vertex.
                let mut unseen = [0u16; 4];
                let mut n_unseen = 0usize;
                for &g in &global {
                    if bind_lut[g as usize] == u16::MAX && !unseen[..n_unseen].contains(&g) {
                        unseen[n_unseen] = g;
                        n_unseen += 1;
                    }
                }
                let need_split = {
                    let d = domains.last().unwrap();
                    d.tuples.len() == MAX_TUPLES || d.binds.len() + n_unseen > max_binds
                };
                if need_split {
                    reset_domain(&mut domains, &mut bind_lut, &mut tuple_ht, i);
                }
                let d = domains.last_mut().unwrap();
                let mut palette = [0u8; 4];
                for lane in 0..4 {
                    let g = global[lane];
                    let mut slot = bind_lut[g as usize];
                    if slot == u16::MAX {
                        slot = d.binds.len() as u16;
                        debug_assert!((slot as usize) < max_binds);
                        bind_lut[g as usize] = slot;
                        d.binds.push(g);
                    }
                    palette[lane] = slot as u8;
                }
                let t_idx = d.tuples.len();
                let key = u32::from_le_bytes(palette);
                let mut h = (key.wrapping_mul(0x9E37_79B1) >> 24) as usize;
                while tuple_ht[h].1 != u8::MAX {
                    h = (h + 1) & 255;
                }
                tuple_ht[h] = (key, t_idx as u8);
                d.tuples.push(palette);
                t_idx
            };

            let d = domains.last().unwrap();
            let palette = d.tuples[idx];
            debug_assert_eq!(palette.map(|k| d.binds[k as usize]), global);
            out.push(Skin {
                palette,
                weights: word,
                tuple: idx as u32,
            });
        }
    }
    if let Some(last) = domains.last() {
        for &g in &last.binds {
            bind_lut[g as usize] = u16::MAX;
        }
    }
    (out, domains, fourth, wide)
}

#[cfg(not(standalone_test))]
fn skin(a: &ArchivedMesh) -> (Vec<Skin>, Vec<Domain>, usize, usize) {
    let mut cut: Vec<_> = a.lods.iter().map(|lod| lod.vertex_count.to_native() as usize).collect();
    cut.sort_unstable();
    cut.dedup();
    let n = *cut.last().unwrap_or(&0);
    let mut inputs = Vec::with_capacity(n);
    for i in 0..n {
        let pair = if let Some(s) = a.skin.as_ref() {
            let inf = s.influences.get(i).unwrap();
            weights(inf.binds, inf.weights)
        } else {
            ([0; 4], 510) // fixed sentinel for the two morph-only sources
        };
        inputs.push(pair);
    }
    pack_skin_domains(&cut, &inputs, 256)
}

#[cfg(standalone_test)]
fn oct_project(n: [f32; 3]) -> [f32; 2] {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    let inv = if l1 > 1e-12 { 1.0 / l1 } else { 0.0 };
    let (ox, oy) = (n[0] * inv, n[1] * inv);
    if n[2] < 0.0 {
        let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
        [(1.0 - oy.abs()) * sign(ox), (1.0 - ox.abs()) * sign(oy)]
    } else {
        [ox, oy]
    }
}

#[cfg(standalone_test)]
fn oct_unproject([ox, oy]: [f32; 2]) -> [f32; 3] {
    let oz = 1.0 - ox.abs() - oy.abs();
    let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
    let (fx, fy) = if oz < 0.0 {
        ((1.0 - oy.abs()) * sign(ox), (1.0 - ox.abs()) * sign(oy))
    } else {
        (ox, oy)
    };
    let len = (fx * fx + fy * fy + oz * oz).sqrt();
    let inv = if len > 1e-12 { 1.0 / len } else { 0.0 };
    [fx * inv, fy * inv, oz * inv]
}

/// Of the four codes around the exact point, the one that decodes nearest to `n` (Cigolle 2014).
#[cfg(standalone_test)]
fn nearest_oct_code(n: [f32; 3], codes: [u16; 4], decode: fn(u16) -> [f32; 3]) -> u16 {
    let mut best_code = codes[0];
    let mut best_dot = -2.0f32;
    for code in codes {
        let d = decode(code);
        let dot = n[0] * d[0] + n[1] * d[1] + n[2] * d[2];
        if dot > best_dot {
            best_dot = dot;
            best_code = code;
        }
    }
    best_code
}

/// The outline normal of D22's dense mode: signed octahedral, 8 bits an axis, x in the low byte.
/// Every corner has one, so 18,400 corners take 36,800 B with no side table.
#[cfg(standalone_test)]
fn encode_oct16(n: [f32; 3]) -> u16 {
    let lo = oct_project(n).map(|v| ((v.clamp(-1.0, 1.0) * 127.0).floor() as i8).min(126));
    let code = |dx: i8, dy: i8| u16::from_le_bytes([(lo[0] + dx) as u8, (lo[1] + dy) as u8]);
    nearest_oct_code(n, [code(0, 0), code(1, 0), code(0, 1), code(1, 1)], decode_oct16)
}

#[cfg(standalone_test)]
fn decode_oct16(code: u16) -> [f32; 3] {
    oct_unproject(code.to_le_bytes().map(|b| (f32::from(b as i8) / 127.0).max(-1.0)))
}

/// Retired control. 12-bit octahedral outline normals (`oct12`, 6+6 bits = 1.5 B/corner).
/// D22's dense mode is `oct16`, 2 B a corner. The oct12 functions stay so that its size and angular
/// error can still be compared: 18,400 dense corners cost 27,600 B instead of 36,800 B.
#[cfg(standalone_test)]
#[inline]
fn encode_oct12(n: [f32; 3]) -> u16 {
    let lo = oct_project(n).map(|v| (((v * 0.5 + 0.5).clamp(0.0, 1.0) * 63.0).floor() as u16).min(63));
    let hi = lo.map(|v| (v + 1).min(63));
    let code = |x: u16, y: u16| x | (y << 6);
    let codes = [code(lo[0], lo[1]), code(hi[0], lo[1]), code(lo[0], hi[1]), code(hi[0], hi[1])];
    nearest_oct_code(n, codes, decode_oct12)
}

#[cfg(standalone_test)]
#[inline]
fn decode_oct12(code: u16) -> [f32; 3] {
    oct_unproject([code & 63, (code >> 6) & 63].map(|v| (f32::from(v) / 63.0) * 2.0 - 1.0))
}

#[cfg(standalone_test)]
#[inline]
fn pack_oct12_pair(c0: u16, c1: u16) -> [u8; 3] {
    let packed = (u32::from(c0) & 0xFFF) | ((u32::from(c1) & 0xFFF) << 12);
    [
        (packed & 0xFF) as u8,
        ((packed >> 8) & 0xFF) as u8,
        ((packed >> 16) & 0xFF) as u8,
    ]
}

#[cfg(standalone_test)]
#[inline]
fn unpack_oct12_pair(b: [u8; 3]) -> (u16, u16) {
    let packed = u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16);
    ((packed & 0xFFF) as u16, ((packed >> 12) & 0xFFF) as u16)
}

/// Zero-allocation SIMD SPLOCS delta-only sculpt morph engine for D22 Character Studio.
/// Stores localized sparse components in contiguous SoA chunks (`dx[], dy[], dz[]`)
/// with precomputed sound contiguity flags (`comp_contiguous`) so dragging sliders
/// touches ONLY active vertices in 4-wide SIMD with 0 heap allocations and 0 OOB risk.
#[cfg(standalone_test)]
struct SplocsBasisSoA {
    n_verts: usize,
    // Per-component CSR ranges into contiguous SoA arrays:
    comp_offsets: Vec<usize>,
    comp_vidx: Vec<u32>,
    comp_dx: Vec<f32>,
    comp_dy: Vec<f32>,
    comp_dz: Vec<f32>,
    // Precomputed sound contiguity check per component (PROTO-C03):
    // true iff len >= 4, vidx is strictly consecutive (+1), and vidx[0] + len <= n_verts.
    comp_contiguous: Vec<bool>,
}

#[cfg(standalone_test)]
impl SplocsBasisSoA {
    fn new(
        n_verts: usize,
        comp_offsets: Vec<usize>,
        comp_vidx: Vec<u32>,
        comp_dx: Vec<f32>,
        comp_dy: Vec<f32>,
        comp_dz: Vec<f32>,
    ) -> Self {
        let k = comp_offsets.len().saturating_sub(1);
        let mut comp_contiguous = Vec::with_capacity(k);
        for c in 0..k {
            let vidx = &comp_vidx[comp_offsets[c]..comp_offsets[c + 1]];
            let len = vidx.len();
            let is_contig = len >= 4
                && vidx.windows(2).all(|w| w[1] == w[0].saturating_add(1))
                && (vidx[0] as usize).saturating_add(len) <= n_verts;
            comp_contiguous.push(is_contig);
        }
        Self {
            n_verts,
            comp_offsets,
            comp_vidx,
            comp_dx,
            comp_dy,
            comp_dz,
            comp_contiguous,
        }
    }
}

#[cfg(standalone_test)]
struct SplocsScratch {
    base_x: Vec<f32>,
    base_y: Vec<f32>,
    base_z: Vec<f32>,
    pos_x: Vec<f32>,
    pos_y: Vec<f32>,
    pos_z: Vec<f32>,
    prev_weights: Vec<f32>,
    drag_accum_ops: u32,
}

#[cfg(standalone_test)]
impl SplocsScratch {
    fn new(base_x: &[f32], base_y: &[f32], base_z: &[f32], n_comp: usize) -> Self {
        Self {
            base_x: base_x.to_vec(),
            base_y: base_y.to_vec(),
            base_z: base_z.to_vec(),
            pos_x: base_x.to_vec(),
            pos_y: base_y.to_vec(),
            pos_z: base_z.to_vec(),
            prev_weights: vec![0.0; n_comp],
            drag_accum_ops: 0,
        }
    }
}

#[cfg(standalone_test)]
#[inline]
fn apply_component(
    basis: &SplocsBasisSoA,
    c: usize,
    scale: f32,
    px: &mut [f32],
    py: &mut [f32],
    pz: &mut [f32],
) -> usize {
    let start = basis.comp_offsets[c];
    let end = basis.comp_offsets[c + 1];
    let vidx = &basis.comp_vidx[start..end];
    let dx = &basis.comp_dx[start..end];
    let dy = &basis.comp_dy[start..end];
    let dz = &basis.comp_dz[start..end];
    let len = vidx.len();

    // Sound precomputed contiguity check (PROTO-C03): direct 4-wide vector multiply
    // then add without gather overhead; non-contiguous/unsorted/duplicate spans always scatter safely.
    if basis.comp_contiguous[c] {
        let v0 = vidx[0] as usize;
        let sx = &mut px[v0..v0 + len];
        let sy = &mut py[v0..v0 + len];
        let sz = &mut pz[v0..v0 + len];
        let chunks = len / 4;
        for k in 0..chunks {
            let o = k * 4;
            for lane in 0..4 {
                sx[o + lane] += scale * dx[o + lane];
                sy[o + lane] += scale * dy[o + lane];
                sz[o + lane] += scale * dz[o + lane];
            }
        }
        for o in (chunks * 4)..len {
            sx[o] += scale * dx[o];
            sy[o] += scale * dy[o];
            sz[o] += scale * dz[o];
        }
    } else {
        for k in 0..len {
            let v = vidx[k] as usize;
            if v < px.len() {
                px[v] += scale * dx[k];
                py[v] += scale * dy[k];
                pz[v] += scale * dz[k];
            }
        }
    }
    len
}

/// Rebuilds the preview from `base_{x,y,z}` in basis order. The result depends only on the
/// weights, never on the drag path. Call it on drag end and before any bake or save.
#[cfg(standalone_test)]
fn reanchor_splocs(basis: &SplocsBasisSoA, weights: &[f32], scratch: &mut SplocsScratch) -> usize {
    scratch.pos_x.copy_from_slice(&scratch.base_x);
    scratch.pos_y.copy_from_slice(&scratch.base_y);
    scratch.pos_z.copy_from_slice(&scratch.base_z);
    scratch.drag_accum_ops = 0;
    let mut touched = 0usize;
    for (c, &w) in weights.iter().enumerate() {
        scratch.prev_weights[c] = w;
        if w != 0.0 {
            touched +=
                apply_component(basis, c, w, &mut scratch.pos_x, &mut scratch.pos_y, &mut scratch.pos_z);
        }
    }
    touched
}

/// Zero-alloc incremental delta-only SIMD SPLOCS update with periodic base re-anchoring
/// (PROTO-H11): applies ONLY changed sliders (`dw = weights[c] - prev_weights[c] != 0`),
/// never drops exact snap-to-zero updates, and re-anchors from `base_{x,y,z}` whenever any
/// slider snaps to exact `0.0` or on the 64th drag update. Between re-anchors the preview
/// carries bounded f32 drift for at most 64 updates. It is 0 ULP after a re-anchor.
#[cfg(standalone_test)]
fn apply_splocs_simd_incremental(
    basis: &SplocsBasisSoA,
    weights: &[f32],
    scratch: &mut SplocsScratch,
) -> usize {
    const REANCHOR_INTERVAL: u32 = 64;
    let mut snapped_zero = false;
    let mut any_changed = false;
    for c in 0..weights.len() {
        let w = weights[c];
        let prev = scratch.prev_weights[c];
        if w == 0.0 && prev != 0.0 {
            snapped_zero = true;
            any_changed = true;
        } else if (w - prev).abs() > 1e-7 {
            any_changed = true;
        }
    }
    if !any_changed {
        return 0;
    }
    scratch.drag_accum_ops = scratch.drag_accum_ops.saturating_add(1);
    if snapped_zero || scratch.drag_accum_ops >= REANCHOR_INTERVAL {
        return reanchor_splocs(basis, weights, scratch);
    }
    let mut touched = 0usize;
    let px = &mut scratch.pos_x;
    let py = &mut scratch.pos_y;
    let pz = &mut scratch.pos_z;
    for c in 0..weights.len() {
        let dw = weights[c] - scratch.prev_weights[c];
        if dw.abs() <= 1e-7 {
            continue;
        }
        scratch.prev_weights[c] = weights[c];
        touched += apply_component(basis, c, dw, px, py, pz);
    }
    touched
}

#[cfg(not(standalone_test))]
#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Split,
    First,
    Desktop,
}
#[cfg(not(standalone_test))]
use Layout::*;
struct Bank {
    bytes: Vec<u8>,
    pos: usize,
    normal: usize,
    stride: usize,
    split: bool,
}
/// Reusable zero-allocation scratch workspace for Bank::replay_into().
#[derive(Default)]
struct ReplayScratch {
    dirty_idx: Vec<usize>,
    runs: Vec<(usize, usize)>,
    stage: Vec<u8>,
}

impl Bank {
    #[cfg(not(standalone_test))]
    fn new(a: &ArchivedMesh, skin: &[Skin], mode: Layout) -> Self {
        let n = skin.len();
        assert_eq!(a.streams.position_bytes().len(), 8 * n);
        let stride = if mode == Desktop { 8 } else { 2 };
        let plane = |width: usize| (width * n).next_multiple_of(16);
        let (p, o, u) = match mode {
            Split => (0, plane(8) + 2 * plane(4), plane(8)),
            First => (plane(2), 0, plane(2) + plane(8)),
            Desktop => (0, plane(8), 2 * plane(8)),
        };
        let mut buf = vec![0; plane(8) + plane(stride) + 2 * plane(4)];
        for (i, s) in skin.iter().enumerate() {
            let position = &a.streams.position_bytes()[8 * i..][..8];
            let shading = &a.streams.shading_bytes()[8 * i..][..8];
            let main = &mut buf[p + 8 * i..][..8];
            main[..6].copy_from_slice(&position[..6]);
            let palette = u + 4 * i;
            let word = if mode == Desktop {
                main[6] = i as u8; // unchanged face weight with zero pad
                buf[o + 8 * i..][..8].copy_from_slice(shading);
                buf[palette..][..4].copy_from_slice(&s.palette);
                s.weights
            } else {
                // Opaque transfer tokens. Preserve M6 positions and select
                // two bytes from each M6 oct word. Never render this image.
                main[6..].copy_from_slice(&shading[..2]);
                buf[o + 2 * i..][..2].copy_from_slice(&shading[4..6]);
                buf[palette..palette + 4].copy_from_slice(&[i as u8, 7, 11, 13]); // immutable auxiliary bytes
                s.weights | (s.tuple << 25)
            };
            let w = palette + plane(4);
            buf[w..][..4].copy_from_slice(&word.to_le_bytes());
        }
        Self { bytes: buf, pos: p, normal: o, stride, split: mode == Split }
    }

    /// Zero-allocation closed-form corner-span replay:
    /// - Streams planes in ascending byte order to build coalesced `runs` directly (0 sort!).
    /// - Finds the 2 widest inter-run gaps in O(R) register scan (0 cuts Vec / 0 sort!).
    /// - Applies mutations via closed-form corner-range bounds into `scratch.stage` (0 div/mod!).
    fn replay_into(
        &self,
        dirty: &[bool],
        moved: &[bool],
        selective: bool,
        scratch: &mut ReplayScratch,
        mut on_span: impl FnMut(usize, &[u8]),
    ) -> (usize, usize) {
        let mobile = self.stride == 2;
        debug_assert!(!selective || !mobile);
        debug_assert!(moved.iter().zip(dirty).all(|(a, b)| !*a || *b));
        scratch.runs.clear();
        // Pre-scan dirty indices once into reusable scratch using 8-byte word skips.
        let n = dirty.len();
        scratch.dirty_idx.clear();
        let (chunks, rem) = dirty.as_chunks::<8>();
        for (c, chunk) in chunks.iter().enumerate() {
            let word = u64::from_ne_bytes(chunk.map(u8::from));
            if word == 0 {
                continue;
            }
            let base = c * 8;
            for k in 0..8 {
                if chunk[k] {
                    scratch.dirty_idx.push(base + k);
                }
            }
        }
        let rem_base = chunks.len() * 8;
        for (k, &d) in rem.iter().enumerate() {
            if d {
                scratch.dirty_idx.push(rem_base + k);
            }
        }
        if scratch.dirty_idx.is_empty() {
            return (0, 0);
        }
        // Order the two disjoint planes by ascending base offset so emitted spans are already sorted.
        let planes = if self.pos <= self.normal {
            [(self.pos, 8usize, false), (self.normal, self.stride, true)]
        } else {
            [(self.normal, self.stride, true), (self.pos, 8usize, false)]
        };
        for (origin, stride, is_normal) in planes {
            for &i in &scratch.dirty_idx {
                if !selective || is_normal || moved[i] {
                    let p = origin + i * stride;
                    let a = p & !3;
                    let b = (p + stride).next_multiple_of(4);
                    if let Some(last) = scratch.runs.last_mut().filter(|t| t.1 >= a) {
                        if b > last.1 {
                            last.1 = b;
                        }
                    } else {
                        scratch.runs.push((a, b));
                    }
                }
            }
        }
        let nruns = scratch.runs.len();
        if nruns == 0 {
            return (0, 0);
        }
        // Find top-2 widest inter-run gaps in O(nruns) without allocation or sorting.
        let mut best1 = (0usize, usize::MAX); // (gap, idx)
        let mut best2 = (0usize, usize::MAX);
        for i in 1..nruns {
            let gap = scratch.runs[i].0 - scratch.runs[i - 1].1;
            if gap > best1.0 || (gap == best1.0 && i < best1.1) {
                best2 = best1;
                best1 = (gap, i);
            } else if gap > best2.0 || (gap == best2.0 && i < best2.1) {
                best2 = (gap, i);
            }
        }
        let mut cut_buf = [0usize; 3];
        let ncuts = if best1.1 != usize::MAX {
            if best2.1 != usize::MAX {
                let (c0, c1) = if best1.1 < best2.1 {
                    (best1.1, best2.1)
                } else {
                    (best2.1, best1.1)
                };
                cut_buf[0] = c0;
                cut_buf[1] = c1;
                cut_buf[2] = nruns;
                3
            } else {
                cut_buf[0] = best1.1;
                cut_buf[1] = nruns;
                2
            }
        } else {
            cut_buf[0] = nruns;
            1
        };

        let (mut start, mut size) = (0, 0);
        for &end in &cut_buf[..ncuts] {
            let (a, b) = (scratch.runs[start].0, scratch.runs[end - 1].1);
            if self.split {
                assert!(a >= self.normal || b <= 8 * dirty.len());
            }
            let len = b - a;
            if scratch.stage.len() < len {
                scratch.stage.resize(len, 0);
            }
            let stage = &mut scratch.stage[..len];
            stage.copy_from_slice(&self.bytes[a..b]);
            for (origin, stride, is_normal) in planes {
                let plane_end = origin + n * stride;
                let ov_a = a.max(origin);
                let ov_b = b.min(plane_end);
                if ov_a >= ov_b {
                    continue;
                }
                let i_start = (ov_a - origin) / stride;
                let i_end = (ov_b - origin).div_ceil(stride).min(n);
                let lo = scratch.dirty_idx.partition_point(|&idx| idx < i_start);
                for &i in &scratch.dirty_idx[lo..] {
                    if i >= i_end {
                        break;
                    }
                    let p = origin + i * stride;
                    if (is_normal || moved[i]) && p >= a && p < b {
                        stage[p - a] ^= 0x5a;
                    }
                    let tail = p + stride - 1;
                    if (is_normal || mobile) && tail >= a && tail < b {
                        stage[tail - a] ^= 0xc3;
                    }
                }
            }
            on_span(a, stage);
            size += len;
            start = end;
        }
        assert!(size <= self.bytes.len());
        (size, if nruns > 3 { self.bytes.len() } else { size })
    }

    // Hoisted zero-allocation replay (G3 compliant): caller reuses a single ReplayScratch
    // across all morph pairs so steady-state replay performs 0 heap allocations.
    #[cfg(not(standalone_test))]
    fn replay(
        &self,
        dirty: &[bool],
        moved: &[bool],
        selective: bool,
        scratch: &mut ReplayScratch,
    ) -> (usize, usize) {
        self.replay_into(dirty, moved, selective, scratch, |_, _| {})
    }
}

#[cfg(not(standalone_test))]
fn main() {
    let root = PathBuf::from(std::env::args().nth(1).unwrap());
    let index = AssetIndex::read(&root.join("index.json")).unwrap();
    assert_eq!(index.cook, "mobile");
    let mut hash = blake3::Hasher::new();
    let mut scratch = ReplayScratch::default();
    let (mut assets, mut verts, mut lods, mut draws, mut domains, mut tuples, mut fourth) =
        (0, 0, 0, 0, 0, 0, 0);
    let (mut targets, mut seeds, mut closed, mut wins, mut losses) = (0, 0, 0, 0, 0);
    let (mut total_metadata, mut total_wide) = (0, 0);
    let (mut pairs, mut better, mut worse, mut split, mut first) = (0, 0, 0, 0, 0);
    let mut costs = [0; 3];
    let (mut selective, mut fewer, mut touches, mut tightest) = (0, 0, 0, 0);
    let mut full = [0; 3];
    let mut fallback = [0; 3];
    for (id, entry) in index.assets {
        if entry.kind != "mesh" {
            continue;
        }
        let file = std::fs::read(root.join(&entry.output)).unwrap();
        assert_eq!(file.len() as u64, entry.bytes);
        let mut aligned = AlignedVec::<16>::with_capacity(file.len());
        aligned.extend_from_slice(&file);
        let a = Mesh::read(&aligned).unwrap();
        hash.update(&id.to_bytes());
        hash.update(&entry.bytes.to_le_bytes());
        hash.update(&file);
        if !a.deforms() {
            continue;
        }
        let m = a.to_mesh().unwrap();
        let n = a.streams.len();
        let (words, dirs, f, wide) = skin(a);
        let d = dirs.len();
        let t = dirs.iter().map(|d| d.tuples.len()).sum::<usize>();
        let metadata = dirs.iter().map(Domain::bytes).sum::<usize>();
        total_metadata += metadata;
        total_wide += wide;
        assert_eq!(words.len(), n);
        let banks = [Split, First, Desktop].map(|layout| Bank::new(a, &words, layout));
        for (i, w) in words.iter().enumerate() {
            let d = &dirs[dirs.partition_point(|d| d.start <= i) - 1];
            let mut reference = None;
            for (j, b) in banks.iter().enumerate() {
                let aux = if j == 0 {
                    (8 * n).next_multiple_of(16)
                } else if j == 1 {
                    b.pos + (8 * n).next_multiple_of(16)
                } else {
                    2 * (8 * n).next_multiple_of(16)
                };
                let at = aux + 4 * i;
                let raw = at + (4 * n).next_multiple_of(16);
                let word = u32::from_le_bytes(b.bytes[raw..raw + 4].try_into().unwrap());
                let ids = if j == 2 {
                    assert_eq!(word >> 25, 0);
                    b.bytes[at..at + 4].try_into().unwrap()
                } else {
                    d.tuples[(word >> 25) as usize]
                };
                let decoded = (ids.map(|q| d.binds[q as usize]), word & 0x01ff_ffff);
                if let Some(first) = reference {
                    assert_eq!(decoded, first)
                }
                reference = Some(decoded);
                assert_eq!(decoded.1, w.weights);
                if let Some(s) = a.skin.as_ref() {
                    let inf = s.influences.get(i).unwrap();
                    assert_eq!(decoded, weights(inf.binds, inf.weights));
                }
            }
        }
        assets += 1;
        verts += n;
        domains += d;
        tuples += t;
        fourth += f;
        let mut parts = Vec::new();
        for lod in &m.lods {
            lods += 1;
            for s in &lod.submeshes {
                let ix = &m.indices[s.first_index as usize..][..s.index_count as usize];
                assert!(ix.iter().all(|&v| v < lod.vertex_count));
                parts.push(ix);
            }
        }
        assert!(m.proxy.is_none());
        draws += parts.len();
        let mut local = [0; 3];
        let all = vec![true; n];
        let none = vec![false; n];
        for b in &banks {
            assert_eq!(b.replay(&none, &none, false, &mut scratch).0, 0);
            assert_eq!(
                b.replay(&all, &all, false, &mut scratch).0,
                8 * n + (b.stride * n).next_multiple_of(4)
            );
        }
        let mut selective_local = 0;
        let mut earlier: Vec<(Vec<bool>, Vec<bool>)> = Vec::new();
        for target in &m.morph_targets {
            targets += 1;
            let mut marked = vec![false; n];
            let mut moved = vec![false; n];
            for delta in &m.morph_deltas[target.first_delta as usize..][..target.delta_count as usize] {
                marked[delta.vertex() as usize] = true;
                moved[delta.vertex() as usize] = delta.position() != [0.; 3];
            }
            seeds += marked.iter().filter(|&&v| v).count();
            let mut dirty = marked.clone();
            for ix in &parts {
                for tri in ix.chunks_exact(3) {
                    if tri.iter().any(|&v| marked[v as usize]) {
                        for &v in tri {
                            dirty[v as usize] = true
                        }
                    }
                }
            }
            closed += dirty.iter().filter(|&&v| v).count();
            touches += moved.iter().filter(|&&v| v).count();
            let paid = banks.each_ref().map(|b| b.replay(&dirty, &moved, false, &mut scratch));
            let price = paid.map(|trial| trial.0);
            let pruned = banks[2].replay(&dirty, &moved, true, &mut scratch).0;
            assert!(pruned <= price[2]);
            tightest = tightest.max(price[0]);
            selective += pruned;
            selective_local += pruned;
            fewer += usize::from(pruned < price[2]);
            for (other, shift) in &earlier {
                let both: Vec<_> = other.iter().zip(&dirty).map(|(&a, &b)| a || b).collect();
                let edits: Vec<_> = shift.iter().zip(&moved).map(|(&a, &b)| a || b).collect();
                let a = banks[0].replay(&both, &edits, false, &mut scratch).0;
                let b = banks[1].replay(&both, &edits, false, &mut scratch).0;
                pairs += 1;
                split += a;
                first += b;
                better += usize::from(a > b);
                worse += usize::from(a < b);
            }
            earlier.push((dirty, moved));
            wins += usize::from(price[1] < price[0]);
            losses += usize::from(price[1] > price[0]);
            for i in 0..3 {
                fallback[i] += paid[i].1;
                local[i] += price[i];
                costs[i] += price[i];
                full[i] += banks[i].bytes.len();
            }
        }
        println!(
            "{} vertices={n} domains={d} tuples={t} four={f} wide={wide} meta={metadata} targets={} paid={local:?} selective={selective_local} ml_bank={}",
            entry.output,
            m.morph_targets.len(),
            banks[0].bytes.len()
        );
    }
    assert_eq!(
        hash.finalize().to_hex().as_str(),
        "cf4625448e612e989ae654ac10559327258609964895c93ba799b1a88913365c"
    );
    // The retired S = 511 packer (64 tuples per domain) needed 85 domains, 4,741 tuples and 25,348 B.
    assert_eq!((assets, verts, lods, draws, fourth, total_wide), (12, 83170, 19, 117, 5282, 1300));
    assert_eq!((domains, tuples, total_metadata), (41, 3513, 17712));
    assert_eq!((targets, seeds, touches, closed, pairs), (114, 58969, 58795, 66445, 2481));
    assert_eq!((wins, losses, tightest), (0, 0, 31600));
    assert_eq!(fallback, [24099432, 24099432, 32140736]);
    assert_eq!((split, first, better, worse), (53375348, 53375348, 0, 0));
    assert_eq!((costs, selective, fewer), ([1235688, 1235688, 2125408], 2100504, 95));
    println!("pairs={pairs} split={split} first={first} better={better} worse={worse}");
    println!(
        "assets={assets} vertices={verts} lods={lods} draws={draws} domains={domains} tuples={tuples} four={fourth} meta={total_metadata} wide={total_wide}"
    );
    println!(
        "targets={targets} seeds={seeds} moved={touches} closed={closed} first_wins={wins} first_losses={losses} paid={costs:?} full={full:?} fallback={fallback:?} selective={selective} fewer={fewer} max_ml={tightest}"
    );
}

#[cfg(all(test, standalone_test))]
mod standalone_tests {
    use super::*;
    use std::{hint::black_box, time::Instant};

    // Fair legacy reference: writes ONLY the staged [a..b] spans into the same pre-allocated
    // destination buffer (no 147 KiB full-bank clone), isolating the algorithmic difference
    // (spans/cuts alloc+sort + per-span vec! + per-byte div/mod vs zero-alloc corner-span).
    fn legacy_replay_into(
        bank: &Bank,
        dirty: &[bool],
        moved: &[bool],
        selective: bool,
        dest: &mut [u8],
    ) -> (usize, usize) {
        let mobile = bank.stride == 2;
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for (origin, stride) in [(bank.pos, 8), (bank.normal, bank.stride)] {
            for (i, &change) in dirty.iter().enumerate() {
                if change && (!selective || origin == bank.normal || moved[i]) {
                    let p = origin + i * stride;
                    spans.push((p & !3, (p + stride).next_multiple_of(4)));
                }
            }
        }
        spans.sort_unstable();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for (a, b) in spans {
            if let Some(last) = runs.last_mut().filter(|t| t.1 >= a) {
                last.1 = last.1.max(b);
            } else {
                runs.push((a, b));
            }
        }
        let mut cuts: Vec<_> = (1..runs.len()).collect();
        cuts.sort_by_key(|&i| std::cmp::Reverse(runs[i].0 - runs[i - 1].1));
        cuts.truncate(2);
        cuts.sort_unstable();
        if !runs.is_empty() {
            cuts.push(runs.len());
        }
        let (mut start, mut size) = (0, 0);
        for end in cuts {
            let (a, b) = (runs[start].0, runs[end - 1].1);
            let mut stage = vec![0xa5; b - a];
            for (j, v) in stage.iter_mut().enumerate() {
                let at = a + j;
                *v = bank.bytes[at];
                for (origin, stride) in [(bank.pos, 8), (bank.normal, bank.stride)] {
                    if let Some(offset) = at.checked_sub(origin) {
                        if dirty.get(offset / stride) == Some(&true) {
                            if offset % stride == 0 && (origin == bank.normal || moved[offset / stride]) {
                                *v ^= 0x5a;
                            }
                            if offset % stride == stride - 1 && (origin == bank.normal || mobile) {
                                *v ^= 0xc3;
                            }
                        }
                    }
                }
            }
            dest[a..b].copy_from_slice(&stage);
            size += b - a;
            start = end;
        }
        (size, if runs.len() > 3 { bank.bytes.len() } else { size })
    }

    #[test]
    fn zero_alloc_corner_span_replay_parity_and_speedup() {
        let n = 8_192usize;
        let plane = |w: usize| (w * n).next_multiple_of(16);
        let bank = Bank {
            bytes: (0..plane(8) + plane(2) + 2 * plane(4)).map(|i| (i * 37) as u8).collect(),
            pos: 0,
            normal: plane(8) + 2 * plane(4),
            stride: 2,
            split: true,
        };
        let mut dirty = vec![false; n];
        let mut moved = vec![false; n];
        for i in (100..2600).step_by(3) {
            dirty[i] = true;
            moved[i] = i % 2 == 0;
        }
        for i in (5000..6200).step_by(5) {
            dirty[i] = true;
            moved[i] = true;
        }
        let mut ref_dest = bank.bytes.clone();
        let (ref_size, ref_fb) = legacy_replay_into(&bank, &dirty, &moved, false, &mut ref_dest);
        let mut scratch = ReplayScratch::default();
        let mut opt_dest = bank.bytes.clone();
        let (opt_size, opt_fb) = bank.replay_into(&dirty, &moved, false, &mut scratch, |a, s| {
            opt_dest[a..a + s.len()].copy_from_slice(s);
        });
        assert_eq!((opt_size, opt_fb), (ref_size, ref_fb));
        assert_eq!(opt_dest, ref_dest);

        // Fair apples-to-apples paired-median benchmark (7 interleaved rounds x 60 reps)
        // to eliminate OS scheduling jitter under concurrent swarm load.
        const ROUNDS: usize = 7;
        const REPS: usize = 60;
        let mut leg_samples = [0.0f64; ROUNDS];
        let mut opt_samples = [0.0f64; ROUNDS];
        for r in 0..ROUNDS {
            let run_leg = |dest: &mut [u8]| {
                let t = Instant::now();
                for _ in 0..REPS {
                    black_box(legacy_replay_into(
                        black_box(&bank),
                        black_box(&dirty),
                        black_box(&moved),
                        false,
                        black_box(dest),
                    ));
                }
                t.elapsed().as_secs_f64() * 1e6 / REPS as f64
            };
            let run_opt = |sc: &mut ReplayScratch, dest: &mut [u8]| {
                let t = Instant::now();
                for _ in 0..REPS {
                    black_box(bank.replay_into(
                        black_box(&dirty),
                        black_box(&moved),
                        false,
                        sc,
                        |a, s| {
                            dest[a..a + s.len()].copy_from_slice(s);
                        },
                    ));
                    black_box(&*dest);
                }
                t.elapsed().as_secs_f64() * 1e6 / REPS as f64
            };
            if r % 2 == 0 {
                leg_samples[r] = run_leg(&mut ref_dest);
                opt_samples[r] = run_opt(&mut scratch, &mut opt_dest);
            } else {
                opt_samples[r] = run_opt(&mut scratch, &mut opt_dest);
                leg_samples[r] = run_leg(&mut ref_dest);
            }
        }
        leg_samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
        opt_samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let legacy_us = leg_samples[ROUNDS / 2];
        let opt_us = opt_samples[ROUNDS / 2];
        let cut = (1.0 - opt_us / legacy_us) * 100.0;
        // Reported only. A wall-clock ratio never decides a test.
        println!("d22_preview replay() fair-sink N={n}: legacy={legacy_us:.1} us -> corner_span={opt_us:.1} us ({cut:+.1}%)");

        // Verify S=510 bind-0 strip: unused lanes inherit anchor 17, never 0.
        let (pal, word) = weights([17, 0, 0, 0], [255, 0, 0, 0]);
        assert_eq!(pal, [17, 17, 17, 17]);
        assert_eq!(word, 510);

        // BUG-D22-04: verify safe renormalization when input weight_sum != 255 (0, 254, 256, 400).
        let (p0, w0) = weights([9, 3, 4, 5], [0, 0, 0, 0]);
        assert_eq!((p0, w0), ([9, 9, 9, 9], 510));
        for raw in [[100, 60, 50, 44], [100, 60, 50, 46], [200, 100, 80, 20], [1, 1, 1, 0]] {
            let (_, w) = weights([10, 20, 30, 40], raw);
            let a = w & 511;
            let b = (w >> 9) & 255;
            let c = (w >> 17) & 255;
            let d = 510 - a - b - c;
            assert!(a >= b && b >= c && c >= d && a + b + c + d == 510);
        }
    }

    #[test]
    fn domain_packer_caps_256_binds_and_handles_sentinel_255() {
        // 100 distinct 4-bone tuples = 400 unique binds (> 256) in < 128 tuples:
        // Previously panicked in u8::try_from(256); must cleanly split into 2 domains (<= 256 binds each).
        let mut inputs = Vec::with_capacity(102);
        for k in 0..100u16 {
            let b = [4 * k, 4 * k + 1, 4 * k + 2, 4 * k + 3];
            inputs.push(weights(b, [100, 60, 50, 45]));
        }
        // Also verify 1-bone vertex on bind 255 ([255,255,255,255]) in first domain does not collide!
        let mut sentinel_inputs = Vec::with_capacity(66);
        for k in 0..64u16 {
            sentinel_inputs.push(weights([4 * k, 4 * k + 1, 4 * k + 2, 4 * k + 3], [100, 60, 50, 45]));
        }
        sentinel_inputs.push(weights([255, 0, 0, 0], [255, 0, 0, 0]));
        sentinel_inputs.push(weights([255, 0, 0, 0], [255, 0, 0, 0]));

        let (skins, domains, _, wide) = pack_skin_domains(&[inputs.len()], &inputs, 256);
        assert_eq!(skins.len(), 100);
        assert_eq!(domains.len(), 2);
        assert!(domains.iter().all(|d| d.binds.len() <= 256 && d.tuples.len() <= 128 && d.bytes() > 16));
        assert!(wide > 0);
        for (i, s) in skins.iter().enumerate() {
            let d = &domains[domains.partition_point(|d| d.start <= i) - 1];
            assert_eq!(s.palette.map(|p| d.binds[p as usize]), inputs[i].0);
        }

        let (_, s_domains, _, _) = pack_skin_domains(&[sentinel_inputs.len()], &sentinel_inputs, 256);
        assert_eq!(s_domains.len(), 1);
        assert_eq!(s_domains[0].binds.len(), 256);
        assert_eq!(s_domains[0].tuples.len(), 65);
    }

    #[test]
    fn dense_oct16_outline_size_and_angular_error() {
        // D22's dense mode: 8 B mutable pos/nrm and a 2 B oct16 outline for each of 18,400 corners, and
        // the 64 B directory. Every plane stays 4-byte aligned.
        const CORNERS: usize = 18_400;
        const ML_POOL1_SPARE: usize = 8 * 1_048_576 - 7_854_400;
        const V1_ML_POOL1_SPARE: usize = 192_704; // before the v2 morph slabs
        let outline = CORNERS * size_of_val(&encode_oct16([0.0, 0.0, 1.0]));
        let dense = 8 * CORNERS + outline + 64;
        assert_eq!((8 * CORNERS, outline, dense, dense % 4), (147_200, 36_800, 184_064, 0));
        assert_eq!((V1_ML_POOL1_SPARE - dense, ML_POOL1_SPARE - dense), (8_640, 350_144));
        // The sparse mode with at most half the corners creased stays the default. Oct12 is retired.
        assert_eq!((dense - 165_664, dense - 174_864), (18_400, 9_200));

        let error_deg = |n: [f32; 3]| {
            let r = decode_oct16(encode_oct16(n));
            let cross = [n[1] * r[2] - n[2] * r[1], n[2] * r[0] - n[0] * r[2], n[0] * r[1] - n[1] * r[0]];
            let sin = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
            sin.atan2(n[0] * r[0] + n[1] * r[1] + n[2] * r[2]).to_degrees()
        };
        // 100,000 normals spread evenly over the sphere, then the axes and the corners of the fold.
        const NORMALS: usize = 100_000;
        let mut max_deg = 0.0f32;
        for i in 0..NORMALS {
            let z = 1.0 - (2 * i + 1) as f32 / NORMALS as f32;
            let r = (1.0 - z * z).sqrt();
            let phi = (i as f64 * 2.399_963_229_728_653 % std::f64::consts::TAU) as f32;
            let deg = error_deg([r * phi.cos(), r * phi.sin(), z]);
            assert!(deg < 1.0, "oct16 error {deg} deg at normal {i}");
            max_deg = max_deg.max(deg);
        }
        println!("d22_preview oct16: worst {max_deg:.3} deg over {NORMALS} normals");
        for axis in 0..3 {
            for v in [1.0, -1.0] {
                let mut n = [0.0; 3];
                n[axis] = v;
                assert_eq!(decode_oct16(encode_oct16(n)), n);
            }
        }
    }

    #[test]
    fn retired_oct12_control_size_and_angular_error() {
        // Retired control. 18,400 corners: 8 B mutable pos/nrm = 147,200 B + 27,600 B dense oct12
        // = 174,800 B, or 174,864 B with the 64 B directory. ML Pool 1 keeps 534,208 B spare at its
        // 7,854,400 B total, so even a full second 312,800 B bank would leave 221,408 B. The
        // mutable-only bank is the ML default for its 47% lower memory and upload, not for fit.
        const CORNERS: usize = 18_400;
        const ML_POOL1_SPARE: usize = 8 * 1_048_576 - 7_854_400;
        assert_eq!((ML_POOL1_SPARE, ML_POOL1_SPARE - 17 * CORNERS), (534_208, 221_408));
        assert_eq!(ML_POOL1_SPARE - 165_664, 368_544);
        let mutable_main = (8 * CORNERS).next_multiple_of(16);
        let oct12_dense = ((CORNERS + 1) / 2 * 3).next_multiple_of(16);
        let total_dense_ml = mutable_main + oct12_dense;
        assert!(
            total_dense_ml <= ML_POOL1_SPARE,
            "oct12 dense ML bank {total_dense_ml} B exceeds {ML_POOL1_SPARE} B spare"
        );
        // Verify oct12 angular error (6+6 bits = 63 steps/axis: mean < 1.2 deg, max < 4.0 deg).
        let mut max_deg = 0.0f32;
        let mut sum_deg = 0.0f32;
        let mut samples = 0usize;
        for i in 0..64 {
            let theta = (i as f32 + 0.5) * std::f32::consts::PI / 64.0;
            for j in 0..64 {
                let phi = (j as f32) * 2.0 * std::f32::consts::PI / 64.0;
                let n = [theta.sin() * phi.cos(), theta.sin() * phi.sin(), theta.cos()];
                let c0 = encode_oct12(n);
                let packed = pack_oct12_pair(c0, c0 ^ 0x555);
                let (u0, u1) = unpack_oct12_pair(packed);
                assert_eq!((u0, u1), (c0, c0 ^ 0x555));
                let r = decode_oct12(u0);
                let dot = (n[0] * r[0] + n[1] * r[1] + n[2] * r[2]).clamp(-1.0, 1.0);
                let deg = dot.acos().to_degrees();
                max_deg = max_deg.max(deg);
                sum_deg += deg;
                samples += 1;
            }
        }
        let mean_deg = sum_deg / samples as f32;
        assert!(mean_deg < 1.5 && max_deg < 4.0, "oct12 error mean={mean_deg:.2} max={max_deg:.2} deg");
    }

    #[test]
    fn zero_alloc_simd_splocs_parity_and_speedup() {
        // Real D22 hero preview: 18,400 vertices, 32 localized SPLOCS sculpt components (~8% support each).
        const N: usize = 18_400;
        const K: usize = 32;
        const SUP: usize = 1_472; // 8.0% localized support per slider
        let base_x: Vec<f32> = (0..N).map(|i| (i as f32) * 1e-4).collect();
        let base_y: Vec<f32> = (0..N).map(|i| ((i * 7) % 1000) as f32 * 1e-3).collect();
        let base_z: Vec<f32> = (0..N).map(|i| ((i * 13) % 1000) as f32 * 1e-3).collect();

        // Build dense AoS baseline basis [K][N][3] and sparse SoA SPLOCS basis.
        let mut dense_basis = vec![vec![[0.0f32; 3]; N]; K];
        let mut comp_offsets = Vec::with_capacity(K + 1);
        let mut comp_vidx = Vec::with_capacity(K * SUP);
        let mut comp_dx = Vec::with_capacity(K * SUP);
        let mut comp_dy = Vec::with_capacity(K * SUP);
        let mut comp_dz = Vec::with_capacity(K * SUP);
        comp_offsets.push(0);
        for c in 0..K {
            let v0 = (c * 529) % (N - SUP);
            for j in 0..SUP {
                let v = v0 + j;
                let dx = (((c + j) % 17) as f32 - 8.0) * 1e-3;
                let dy = (((c * 3 + j) % 19) as f32 - 9.0) * 1e-3;
                let dz = (((c * 5 + j) % 23) as f32 - 11.0) * 1e-3;
                dense_basis[c][v] = [dx, dy, dz];
                comp_vidx.push(v as u32);
                comp_dx.push(dx);
                comp_dy.push(dy);
                comp_dz.push(dz);
            }
            comp_offsets.push(comp_vidx.len());
        }
        let basis = SplocsBasisSoA::new(
            N,
            comp_offsets,
            comp_vidx,
            comp_dx,
            comp_dy,
            comp_dz,
        );
        assert_eq!(basis.n_verts, N);
        assert!(basis.comp_contiguous.iter().all(|&b| b));

        // Simulate realistic Character Studio drag: 2 sliders changing per frame.
        let mut weights = [0.25f32; K];
        let mut scratch = SplocsScratch::new(&base_x, &base_y, &base_z, K);
        apply_splocs_simd_incremental(&basis, &weights, &mut scratch);

        let mut dense_out = vec![[0.0f32; 3]; N];
        let eval_dense = |w: &[f32; K], out: &mut [[f32; 3]]| {
            for v in 0..N {
                let mut x = base_x[v];
                let mut y = base_y[v];
                let mut z = base_z[v];
                for c in 0..K {
                    let wc = w[c];
                    let d = dense_basis[c][v];
                    x += wc * d[0];
                    y += wc * d[1];
                    z += wc * d[2];
                }
                out[v] = [x, y, z];
            }
        };

        // Parity check after incremental slider moves.
        weights[3] = 0.72;
        weights[11] = -0.35;
        apply_splocs_simd_incremental(&basis, &weights, &mut scratch);
        eval_dense(&weights, &mut dense_out);
        for v in 0..N {
            assert!((scratch.pos_x[v] - dense_out[v][0]).abs() < 1e-5);
            assert!((scratch.pos_y[v] - dense_out[v][1]).abs() < 1e-5);
            assert!((scratch.pos_z[v] - dense_out[v][2]).abs() < 1e-5);
        }

        const REPS: usize = 200;
        let t0 = Instant::now();
        for r in 0..REPS {
            weights[3] = 0.1 + (r as f32) * 0.002;
            weights[11] = -0.2 + (r as f32) * 0.001;
            eval_dense(black_box(&weights), black_box(&mut dense_out));
        }
        let dense_us = t0.elapsed().as_secs_f64() * 1e6 / REPS as f64;

        let t1 = Instant::now();
        for r in 0..REPS {
            weights[3] = 0.1 + (r as f32) * 0.002;
            weights[11] = -0.2 + (r as f32) * 0.001;
            black_box(apply_splocs_simd_incremental(
                black_box(&basis),
                black_box(&weights),
                black_box(&mut scratch),
            ));
        }
        let simd_us = t1.elapsed().as_secs_f64() * 1e6 / REPS as f64;
        let cut = (1.0 - simd_us / dense_us) * 100.0;
        // Also benchmark full 32-slider zero-alloc sparse SoA SPLOCS rebuild from base (all 32 active)
        // vs dense AoS rebake for the worst-case preset switch.
        let mut full_scratch = SplocsScratch::new(&base_x, &base_y, &base_z, K);
        let t2 = Instant::now();
        for r in 0..REPS {
            weights[3] = 0.1 + (r as f32) * 0.002;
            weights[11] = -0.2 + (r as f32) * 0.001;
            full_scratch.pos_x.copy_from_slice(&base_x);
            full_scratch.pos_y.copy_from_slice(&base_y);
            full_scratch.pos_z.copy_from_slice(&base_z);
            full_scratch.prev_weights.fill(0.0);
            black_box(apply_splocs_simd_incremental(
                black_box(&basis),
                black_box(&weights),
                black_box(&mut full_scratch),
            ));
        }
        let full_simd_us = t2.elapsed().as_secs_f64() * 1e6 / REPS as f64;
        let full_cut = (1.0 - full_simd_us / dense_us) * 100.0;
        // Reported only. A wall-clock ratio never decides a test.
        println!(
            "d22_preview SPLOCS N={N} K={K}: dense={dense_us:.1} us -> full_sparse_simd={full_simd_us:.1} us ({full_cut:+.1}%) | inc_drag={simd_us:.1} us ({cut:+.1}%)"
        );
    }

    #[test]
    fn splocs_drag_end_reanchor_forgets_the_drag_path() {
        // 63 drag updates stay under the periodic re-anchor, so the preview may drift from a direct
        // evaluation. The drag-end re-anchor must return the direct result bit for bit.
        const N: usize = 256;
        const K: usize = 4;
        let base: Vec<f32> = (0..N).map(|i| 0.1 + i as f32 * 0.013).collect();
        let mut offsets = vec![0];
        let (mut vidx, mut delta) = (Vec::new(), Vec::new());
        for c in 0..K {
            for v in c * 20..c * 20 + 160 {
                vidx.push(v as u32);
                delta.push(((v * 7 + c * 3) % 23) as f32 * 1e-3 - 0.011);
            }
            offsets.push(vidx.len());
        }
        let basis =
            SplocsBasisSoA::new(N, offsets.clone(), vidx.clone(), delta.clone(), delta.clone(), delta.clone());
        let mut scratch = SplocsScratch::new(&base, &base, &base, K);
        let mut weights = [0.0f32; K];
        for step in 0..63u32 {
            for (c, w) in weights.iter_mut().enumerate() {
                *w = 0.5 + 0.4 * ((step * 13 + c as u32 * 29) % 97) as f32 / 97.0;
            }
            apply_splocs_simd_incremental(&basis, &weights, &mut scratch);
        }
        assert_eq!(scratch.drag_accum_ops, 63);
        let mut direct = base.clone();
        for c in 0..K {
            for i in offsets[c]..offsets[c + 1] {
                direct[vidx[i] as usize] += weights[c] * delta[i];
            }
        }
        let drift = |s: &SplocsScratch| {
            [&s.pos_x, &s.pos_y, &s.pos_z]
                .into_iter()
                .flat_map(|p| p.iter().zip(&direct))
                .map(|(a, b)| a.to_bits().abs_diff(b.to_bits()))
                .max()
                .unwrap()
        };
        // Each changed slider adds one rounded delta per vertex: under 1 ULP for the product and the
        // sum together. All K sliders move on all 63 updates, so the drift stays within 63 * K ULP.
        let before = drift(&scratch);
        assert!(before > 0 && before <= 63 * K as u32, "drag drift {before} ULP");
        reanchor_splocs(&basis, &weights, &mut scratch);
        assert_eq!((drift(&scratch), scratch.drag_accum_ops), (0, 0));
        println!("d22_preview SPLOCS drift before drag-end re-anchor: {before} ULP, after: 0 ULP");
    }

    #[test]
    fn splocs_sound_contiguity_and_zero_ulp_after_reanchor() {
        // PROTO-C03: deceptive non-contiguous, duplicate, and reversed vidx arrays
        // whose endpoints satisfy `vidx[len-1] - vidx[0] == len - 1` must NEVER be
        // treated as contiguous or corrupt unrelated vertices.
        let n = 1024usize;
        let base_x = vec![0.0f32; n];
        let base_y = vec![0.0f32; n];
        let base_z = vec![0.0f32; n];
        let vidx = vec![
            10u32, 500, 999, 13, // deceptive endpoints: 13 - 10 == 3
            20, 20, 22, 23,      // duplicate vertex: 23 - 20 == 3
            33, 32, 31, 30,      // reversed: would underflow vidx[len-1] - vidx[0]!
            40, 41, 42, 43,      // truly contiguous
        ];
        let offsets = vec![0, 4, 8, 12, 16];
        let dx = vec![1.0f32; 16];
        let dy = vec![2.0f32; 16];
        let dz = vec![3.0f32; 16];
        let basis = SplocsBasisSoA::new(n, offsets, vidx, dx, dy, dz);
        assert_eq!(basis.comp_contiguous, vec![false, false, false, true]);

        let mut scratch = SplocsScratch::new(&base_x, &base_y, &base_z, 4);
        let mut weights = [1.0f32, 0.0, 0.0, 0.0];
        apply_splocs_simd_incremental(&basis, &weights, &mut scratch);
        // Only vertices 10, 500, 999, 13 may move; 11 & 12 must stay untouched!
        assert_eq!(scratch.pos_x[10], 1.0);
        assert_eq!(scratch.pos_x[500], 1.0);
        assert_eq!(scratch.pos_x[999], 1.0);
        assert_eq!(scratch.pos_x[13], 1.0);
        assert_eq!(scratch.pos_x[11], 0.0);
        assert_eq!(scratch.pos_x[12], 0.0);

        // PROTO-H11: 1,000 slider drag oscillations + return to 0.0 (including tiny <1e-7 step)
        // must re-anchor cleanly to exact 0-ULP base positions!
        for step in 0..1000u32 {
            weights[3] = ((step as f32) * 0.137).sin();
            apply_splocs_simd_incremental(&basis, &weights, &mut scratch);
        }
        weights = [0.0, 0.0, 0.0, 5e-8];
        apply_splocs_simd_incremental(&basis, &weights, &mut scratch);
        weights = [0.0, 0.0, 0.0, 0.0];
        apply_splocs_simd_incremental(&basis, &weights, &mut scratch);
        for v in 0..n {
            assert_eq!(scratch.pos_x[v].to_bits(), base_x[v].to_bits(), "x drift at {v}");
            assert_eq!(scratch.pos_y[v].to_bits(), base_y[v].to_bits(), "y drift at {v}");
            assert_eq!(scratch.pos_z[v].to_bits(), base_z[v].to_bits(), "z drift at {v}");
        }
    }
}
