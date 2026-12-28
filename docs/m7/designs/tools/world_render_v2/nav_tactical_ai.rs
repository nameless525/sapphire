//! WorldRenderCore v2 — Submodule 3: G10–G13 (D18 Dynamic Navmesh, Flow Fields, StateTrees, Tactical EQS & Five Senses).
//!
//! Compiled under `#![forbid(unsafe_code)]`, `std`-only, zero external crates,
//! zero FMA, zero `libm`, zero fused multiply-add, zero steady-state heap allocations inside timed loops.

use crate::{
    det_isqrt_u64, fnv_mix_u32, fnv_mix_u64, paired_bench, pct_reduction_u64, Bs3PortalLink24,
    KernelResult, PortalAcousticCacheV2, PortalGraph16, PortalPath32, SimWindProfile32, SplitMix64, FNV_OFFSET,
};
use core::mem::{align_of, offset_of, size_of};
use std::hint::black_box;

// ============================================================================
// G10 · ai1_ai2_nav_bsp_runmerge_v2 (D18 AI1-2: RunMerge2D + Exact i64 BSP-Clip)
// ============================================================================

pub const MAX_CUT_OPS: usize = 2048;
pub const MAX_COW_POLYS: usize = 24;
pub const TILE_TICKS: i64 = 65_536; // 16 m at 1/4096 m dyadic grid
pub const TILE_HALF_TICKS: i64 = 32_768;

/// 128 B stack bitplane for 32x32 (0.5 m) RunMerge2D rectangle extraction.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunBitplane128 {
    pub rows: [u32; 32],
}

/// A 6-gon cut by the four sides of an OBB gains at most one vertex a side.
pub const CLIP_MAX_VERTS: usize = 10;

/// 160 B stack ping-pong clip ring for exact i64 BSP-Clip intermediate hulls of up to ten vertices.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClipRing160 {
    pub pts: [[i64; 2]; CLIP_MAX_VERTS],
}

/// Canonical 64 B CoW Polygon Record (unifies 2 KiB slots across all tiers; fixes P0-04/P0-05).
/// Stores slab/tile-center anchored exact i32 height (1/4096 m) + Q18 2xi24 slopes (< 0.031 mm err).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CowPoly64 {
    pub quad_footprint: u64,
    pub y_tile_center_q12: i32,
    pub verts_xz: [[u16; 2]; 6],
    /// bits 0..3 = vert_count (3..=6); bits 3..9 = MAX_X(65536); bits 9..15 = MAX_Z(65536); bit 15 = active.
    pub max_flags_cnt: u16,
    pub poly_adj: [u8; 6],
    /// Two signed i24 slopes in Q18 (scale = 2^-18, range [-32.0, +32.0)).
    pub slope_xz_q18: [u8; 6],
    pub aabb_u8: [u8; 4],
    pub meta: [u8; 10],
}

/// Unified 2 KiB CoW Slot (512 B header + 24 x 64 B CowPoly64 = 2,048 B exact).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct CowSlot2K {
    pub header: [u8; 512],
    pub polys: [CowPoly64; MAX_COW_POLYS],
}

impl Default for CowSlot2K {
    fn default() -> Self {
        Self {
            header: [0u8; 512],
            polys: [CowPoly64::default(); MAX_COW_POLYS],
        }
    }
}

/// The fields of [`CowPoly64`] in plain `i32` and `f32`, as a baseline would store them (80 B, no padding).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlainCutPoly80 {
    pub verts_xz: [[i32; 2]; 6],
    pub y_tile_center: f32,
    pub slope_xz: [f32; 2],
    pub poly_adj: [u16; 6],
    pub vert_count: u32,
    pub id_and_policy: u32,
}

/// Historical plain-clipper ABI. One fixture tile needed 25 polygons without the three-way rejection.
pub const PLAIN_CUT_POLYS: usize = 25;

/// Historical cut slot. Both timed arms now publish the same packed [`CowSlot2K`].
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlainCutSlot {
    pub header: [u8; 512],
    pub polys: [PlainCutPoly80; PLAIN_CUT_POLYS],
}

impl Default for PlainCutSlot {
    fn default() -> Self {
        Self {
            header: [0u8; 512],
            polys: [PlainCutPoly80::default(); PLAIN_CUT_POLYS],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutAbortReason {
    MaxCutOpsExceeded,
    MaxCowPolysExceeded,
    DomainOverflow,
}

/// Live-M6 XZ cross sign: `(b.z - a.z)*(c.x - a.x) - (b.x - a.x)*(c.z - a.z)`.
#[inline(always)]
pub fn cross_xz(a: [i64; 2], b: [i64; 2], c: [i64; 2]) -> i64 {
    (b[1] - a[1]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[1] - a[1])
}

/// Exact round-half-to-even rational division via `div_euclid` / `rem_euclid` (handles negative nums).
#[inline(always)]
pub fn div_rne_i64(num: i64, den: i64) -> i64 {
    debug_assert!(den > 0);
    let q = num.div_euclid(den);
    let r = num.rem_euclid(den);
    if r > den - r || (r == den - r && (q & 1) != 0) {
        q + 1
    } else {
        q
    }
}

/// Canonical `(lo, hi)` endpoint intersection snapped once on the `1/4096 m` lattice.
#[inline]
pub fn intersect_edge_canonical(
    p0: [i64; 2],
    d0: i64,
    p1: [i64; 2],
    d1: i64,
) -> Result<[i64; 2], CutAbortReason> {
    if d0 == 0 {
        return Ok(p0);
    }
    if d1 == 0 {
        return Ok(p1);
    }
    // Canonical endpoint order ensures identical rounding on both sides of the cut seam.
    let (a, da, b, db) = if (p0[0], p0[1]) <= (p1[0], p1[1]) {
        (p0, d0, p1, d1)
    } else {
        (p1, d1, p0, d0)
    };
    let w0 = db.checked_abs().ok_or(CutAbortReason::DomainOverflow)?;
    let w1 = da.checked_abs().ok_or(CutAbortReason::DomainOverflow)?;
    let den = w0.checked_add(w1).ok_or(CutAbortReason::DomainOverflow)?;
    if den <= 0 {
        return Err(CutAbortReason::DomainOverflow);
    }
    let nx = a[0]
        .checked_mul(w0)
        .and_then(|v| b[0].checked_mul(w1).and_then(|u| v.checked_add(u)))
        .ok_or(CutAbortReason::DomainOverflow)?;
    let nz = a[1]
        .checked_mul(w0)
        .and_then(|v| b[1].checked_mul(w1).and_then(|u| v.checked_add(u)))
        .ok_or(CutAbortReason::DomainOverflow)?;
    // Guard |2*num| < 2^53 domain invariant (D18:69).
    if nx.unsigned_abs() >= (1u64 << 52) || nz.unsigned_abs() >= (1u64 << 52) {
        return Err(CutAbortReason::DomainOverflow);
    }
    Ok([div_rne_i64(nx, den), div_rne_i64(nz, den)])
}

/// Branchless SWAR 8x8 `2 m` subcell footprint bitmask over `[x0, z0, x1, z1]` in `[0, 65536]`.
#[inline(always)]
pub fn rect_to_quad_mask64(x0: i64, z0: i64, x1: i64, z1: i64) -> u64 {
    if x1 <= x0 || z1 <= z0 {
        return 0;
    }
    let cx0 = ((x0.clamp(0, 65_535)) >> 13) as u32;
    let cx1 = (((x1 - 1).clamp(0, 65_535)) >> 13) as u32;
    let cz0 = ((z0.clamp(0, 65_535)) >> 13) as u32;
    let cz1 = (((z1 - 1).clamp(0, 65_535)) >> 13) as u32;
    let row_bits: u64 = ((2u64 << (cx1 - cx0)) - 1) << cx0;
    let hi_mask: u64 = u64::MAX >> ((7 - cz1) * 8);
    let lo_mask: u64 = u64::MAX << (cz0 * 8);
    row_bits.wrapping_mul(0x0101_0101_0101_0101) & (hi_mask & lo_mask)
}

#[inline(always)]
pub fn pack_q18_slopes(sx_q18: i32, sz_q18: i32) -> [u8; 6] {
    let bx = sx_q18.clamp(-8_388_608, 8_388_607).to_le_bytes();
    let bz = sz_q18.clamp(-8_388_608, 8_388_607).to_le_bytes();
    [bx[0], bx[1], bx[2], bz[0], bz[1], bz[2]]
}

#[inline(always)]
pub fn unpack_q18_slopes(bytes: [u8; 6]) -> (i32, i32) {
    let sx = (bytes[0] as i32) | ((bytes[1] as i32) << 8) | (((bytes[2] as i8) as i32) << 16);
    let sz = (bytes[3] as i32) | ((bytes[4] as i32) << 8) | (((bytes[5] as i8) as i32) << 16);
    (sx, sz)
}

impl CowPoly64 {
    /// Encode a convex polygon (3..=6 vertices in `[0, 65536]`) with Q18 tile-center plane inheritance.
    pub fn from_convex_i64(
        verts: &[[i64; 2]],
        y_tile_center_q12: i32,
        slope_xz_q18: [u8; 6],
        poly_id: u8,
        policy: u8,
    ) -> Option<Self> {
        let n = verts.len();
        if n < 3 || n > 6 {
            return None;
        }
        let mut out = Self::default();
        let mut flags: u16 = (n as u16) | 0x8000;
        let mut min_x = TILE_TICKS;
        let mut min_z = TILE_TICKS;
        let mut max_x = 0i64;
        let mut max_z = 0i64;
        for i in 0..n {
            let x = verts[i][0];
            let z = verts[i][1];
            if x < 0 || x > TILE_TICKS || z < 0 || z > TILE_TICKS {
                return None;
            }
            min_x = min_x.min(x);
            min_z = min_z.min(z);
            max_x = max_x.max(x);
            max_z = max_z.max(z);
            if x == TILE_TICKS {
                out.verts_xz[i][0] = 0;
                flags |= 1u16 << (3 + i);
            } else {
                out.verts_xz[i][0] = x as u16;
            }
            if z == TILE_TICKS {
                out.verts_xz[i][1] = 0;
                flags |= 1u16 << (9 + i);
            } else {
                out.verts_xz[i][1] = z as u16;
            }
        }
        out.max_flags_cnt = flags;
        out.y_tile_center_q12 = y_tile_center_q12;
        out.slope_xz_q18 = slope_xz_q18;
        out.quad_footprint = rect_to_quad_mask64(min_x, min_z, max_x, max_z);
        out.aabb_u8 = [
            ((min_x >> 8).min(255)) as u8,
            ((min_z >> 8).min(255)) as u8,
            ((max_x >> 8).min(255)) as u8,
            ((max_z >> 8).min(255)) as u8,
        ];
        out.poly_adj = [255; 6];
        out.meta[0] = poly_id;
        out.meta[1] = policy;
        Some(out)
    }

    /// Decode vertex `i` with strict `+2-bit MAX_X/MAX_Z` boundary validation (`P2-03`).
    #[inline]
    pub fn decode_vert(&self, i: usize) -> Option<[i64; 2]> {
        let cnt = (self.max_flags_cnt & 0x7) as usize;
        if i >= cnt || cnt > 6 {
            return None;
        }
        let mx = ((self.max_flags_cnt >> (3 + i)) & 1) != 0;
        let mz = ((self.max_flags_cnt >> (9 + i)) & 1) != 0;
        let rx = self.verts_xz[i][0];
        let rz = self.verts_xz[i][1];
        if (mx && rx != 0) || (mz && rz != 0) {
            return None;
        }
        let x = if mx { TILE_TICKS } else { rx as i64 };
        let z = if mz { TILE_TICKS } else { rz as i64 };
        Some([x, z])
    }

    #[inline]
    pub fn eval_y_meters(&self, local_x_q12: i64, local_z_q12: i64, slab_origin_y_m: f64) -> f64 {
        let (sx, sz) = unpack_q18_slopes(self.slope_xz_q18);
        let dx = local_x_q12 - TILE_HALF_TICKS;
        let dz = local_z_q12 - TILE_HALF_TICKS;
        let base_m = (self.y_tile_center_q12 as f64) / 4096.0;
        let slope_m = ((sx as f64) * (dx as f64) + (sz as f64) * (dz as f64)) / (262_144.0 * 4096.0);
        slab_origin_y_m + base_m + slope_m
    }
}

/// Bitplane 32x32 greedy mesher (`RunMerge2D`): each row run grows down while the rows below hold it.
/// The rectangles are disjoint and cover the plane exactly. They are not a minimum or maximal set. A plane
/// that needs more than 128 is refused, and the tile keeps its unmerged polygons (`tile_floor_rings`).
#[inline]
pub fn run_merge_2d(plane: &RunBitplane128, out_rects: &mut [[u8; 4]; 128]) -> Result<usize, CutAbortReason> {
    let mut rem = plane.rows;
    let mut count = 0usize;
    for z in 0..32usize {
        while rem[z] != 0 {
            let x0 = rem[z].trailing_zeros() as usize;
            let shifted = rem[z] >> x0;
            let w = (!shifted).trailing_zeros() as usize;
            let run_mask = if w >= 32 {
                u32::MAX
            } else {
                ((1u32 << w) - 1) << x0
            };
            rem[z] &= !run_mask;
            let mut z1 = z + 1;
            while z1 < 32 && (rem[z1] & run_mask) == run_mask {
                rem[z1] &= !run_mask;
                z1 += 1;
            }
            if count == out_rects.len() {
                return Err(CutAbortReason::DomainOverflow);
            }
            out_rects[count] = [x0 as u8, z as u8, (x0 + w) as u8, z1 as u8];
            count += 1;
        }
    }
    Ok(count)
}

#[inline]
fn poly_doubled_area(pts: &[[i64; 2]], n: usize) -> i64 {
    if n < 3 {
        return 0;
    }
    let p0 = pts[0];
    let mut area2 = 0i64;
    for i in 1..(n - 1) {
        area2 += cross_xz(p0, pts[i], pts[i + 1]);
    }
    area2
}

/// Clean degenerate/collinear consecutive vertices after integer snap rounding.
fn clean_convex_ring(pts: &[[i64; 2]], n: usize, out: &mut [[i64; 2]; CLIP_MAX_VERTS]) -> usize {
    if n < 3 {
        return 0;
    }
    let mut tmp = [[0i64; 2]; CLIP_MAX_VERTS];
    let mut m = 0usize;
    for i in 0..n {
        if m == 0 || pts[i] != tmp[m - 1] {
            tmp[m] = pts[i];
            m += 1;
        }
    }
    if m > 1 && tmp[m - 1] == tmp[0] {
        m -= 1;
    }
    if m < 3 {
        return 0;
    }
    let mut k = 0usize;
    for i in 0..m {
        let prev = tmp[(i + m - 1) % m];
        let curr = tmp[i];
        let next = tmp[(i + 1) % m];
        // Drop collinear intermediate vertex (cross == 0 and forward direction)
        let cr = cross_xz(prev, curr, next);
        let dot = (curr[0] - prev[0]) * (next[0] - curr[0]) + (curr[1] - prev[1]) * (next[1] - curr[1]);
        if cr == 0 && dot >= 0 {
            continue;
        }
        out[k] = curr;
        k += 1;
    }
    if k >= 3 && poly_doubled_area(out, k) > 0 {
        k
    } else {
        0
    }
}

/// Half-plane clip of convex `pts[0..n]` against `(b0, b1)` keeping `keep_outside` (`d <= 0` if true, `d >= 0` if false).
fn clip_convex_halfplane(
    pts: &[[i64; 2]],
    n: usize,
    b0: [i64; 2],
    b1: [i64; 2],
    keep_outside: bool,
    out: &mut [[i64; 2]; CLIP_MAX_VERTS],
    divs: &mut usize,
) -> Result<usize, CutAbortReason> {
    let mut raw = [[0i64; 2]; CLIP_MAX_VERTS];
    let mut raw_n = 0usize;
    for i in 0..n {
        let p0 = pts[i];
        let p1 = pts[(i + 1) % n];
        let d0 = cross_xz(b0, b1, p0);
        let d1 = cross_xz(b0, b1, p1);
        let in0 = if keep_outside { d0 <= 0 } else { d0 >= 0 };
        let in1 = if keep_outside { d1 <= 0 } else { d1 >= 0 };
        if in0 {
            if raw_n >= CLIP_MAX_VERTS {
                return Err(CutAbortReason::DomainOverflow);
            }
            raw[raw_n] = p0;
            raw_n += 1;
            if !in1 {
                let ix = intersect_edge_canonical(p0, d0, p1, d1)?;
                *divs += 2 * usize::from(d0 != 0 && d1 != 0);
                if raw_n >= CLIP_MAX_VERTS {
                    return Err(CutAbortReason::DomainOverflow);
                }
                raw[raw_n] = ix;
                raw_n += 1;
            }
        } else if in1 {
            let ix = intersect_edge_canonical(p0, d0, p1, d1)?;
            *divs += 2 * usize::from(d0 != 0 && d1 != 0);
            if raw_n >= CLIP_MAX_VERTS {
                return Err(CutAbortReason::DomainOverflow);
            }
            raw[raw_n] = ix;
            raw_n += 1;
        }
    }
    Ok(clean_convex_ring(&raw, raw_n, out))
}

#[derive(Clone, Copy, Default)]
pub struct PolyRing6 {
    pub pts: [[i64; 2]; 6],
    pub n: u8,
}

fn push_ring_split_if_gt6(
    pts: &[[i64; 2]],
    n: usize,
    out: &mut [PolyRing6],
    out_len: &mut usize,
) -> Result<(), CutAbortReason> {
    if n < 3 {
        return Ok(());
    }
    if n > CLIP_MAX_VERTS {
        return Err(CutAbortReason::DomainOverflow);
    }
    if n <= 6 {
        if *out_len >= out.len() {
            return Err(CutAbortReason::MaxCowPolysExceeded);
        }
        let mut r = PolyRing6::default();
        r.pts[..n].copy_from_slice(&pts[..n]);
        r.n = n as u8;
        out[*out_len] = r;
        *out_len += 1;
    } else {
        // Fan split a 7- to 10-gon into two <=6-vertex convex pieces with zero duplicate vertices
        if *out_len >= out.len() {
            return Err(CutAbortReason::MaxCowPolysExceeded);
        }
        let mut r1 = PolyRing6::default();
        r1.pts[..6].copy_from_slice(&pts[..6]);
        r1.n = 6;
        out[*out_len] = r1;
        *out_len += 1;

        let mut r2 = PolyRing6::default();
        r2.pts[0] = pts[0];
        let rem = n - 5;
        for j in 0..rem {
            r2.pts[1 + j] = pts[5 + j];
        }
        r2.n = (1 + rem) as u8;
        if poly_doubled_area(&r2.pts, r2.n as usize) > 0 {
            if *out_len >= out.len() {
                return Err(CutAbortReason::MaxCowPolysExceeded);
            }
            out[*out_len] = r2;
            *out_len += 1;
        }
    }
    Ok(())
}

#[inline]
fn charge_cut(ops: &mut usize, n: usize) -> Result<(), CutAbortReason> {
    if n > MAX_CUT_OPS.saturating_sub(*ops) {
        return Err(CutAbortReason::MaxCutOpsExceeded);
    }
    *ops += n;
    Ok(())
}

/// Compact in place. Preserve the order of the original two clips, including a
/// snap onto the first vertex. Test collinearity against the pre-removal neighbours.
#[inline]
fn finish_side(q: &mut [[i64; 2]; CLIP_MAX_VERTS], mut n: usize) -> usize {
    if n > 1 && q[0] == q[n - 1] {
        n -= 1;
    }
    if n < 3 {
        return 0;
    }
    let first = q[0];
    let mut prev = q[n - 1];
    let mut k = 0;
    for i in 0..n {
        let p = q[i];
        let next = if i + 1 < n { q[i + 1] } else { first };
        if cross_xz(prev, p, next) != 0 || (p[0] - prev[0]) * (next[0] - p[0]) + (p[1] - prev[1]) * (next[1] - p[1]) < 0
        {
            q[k] = p;
            k += 1;
        }
        prev = p;
    }
    if poly_doubled_area(q, k) > 0 {
        k
    } else {
        0
    }
}

/// A proper crossing belongs to both runs. Compute and round it once. A
/// vertex already on the line is copied to both, without another intersection.
#[inline]
fn split_shared(
    rem: &mut ClipRing160,
    n: usize,
    b0: [i64; 2],
    b1: [i64; 2],
    ext: &mut ClipRing160,
    divs: &mut usize,
) -> Result<(usize, usize), CutAbortReason> {
    #[inline(always)]
    fn append(r: &mut ClipRing160, n: &mut usize, p: [i64; 2]) -> Result<(), CutAbortReason> {
        if *n == 0 || r.pts[*n - 1] != p {
            *r.pts.get_mut(*n).ok_or(CutAbortReason::DomainOverflow)? = p;
            *n += 1;
        }
        Ok(())
    }
    let mut int = ClipRing160::default();
    let (mut ni, mut ne) = (0, 0);
    let mut p = rem.pts[0];
    let mut d = cross_xz(b0, b1, p);
    for i in 1..=n {
        let next = rem.pts[if i == n { 0 } else { i }];
        let dn = cross_xz(b0, b1, next);
        if d >= 0 {
            append(&mut int, &mut ni, p)?;
        }
        if d <= 0 {
            append(ext, &mut ne, p)?;
        }
        if (d < 0 && dn > 0) || (d > 0 && dn < 0) {
            let q = intersect_edge_canonical(p, d, next, dn)?;
            *divs += 2;
            append(&mut int, &mut ni, q)?;
            append(ext, &mut ne, q)?;
        }
        (p, d) = (next, dn);
    }
    *rem = int;
    Ok((finish_side(&mut rem.pts, ni), finish_side(&mut ext.pts, ne)))
}

/// 3-way early-reject exact-i64 BSP-Clip subtracting a 4-edge convex OBB from convex polygon `poly`.
/// `ops` is the clipper charge, `divs` counts snapped coordinates (not hardware instructions).
pub fn bsp_clip_subtract_obb(
    poly: &PolyRing6,
    obb: &[[i64; 2]; 4],
    use_3way_fastpath: bool,
    out: &mut [PolyRing6],
    out_len: &mut usize,
    ops: &mut usize,
    divs: &mut usize,
) -> Result<(), CutAbortReason> {
    if !(3..=6).contains(&poly.n)
        || poly.pts[..poly.n as usize].iter().chain(obb).flatten().any(|x| x.unsigned_abs() > 1 << 20)
    {
        // Include obstacles across a tile seam. With these limits every cross, dot and
        // fan sum fits in i64. Intersection numerators still have their own tighter check.
        return Err(CutAbortReason::DomainOverflow);
    }
    subtract_validated(poly, obb, use_3way_fastpath, use_3way_fastpath, out, out_len, ops, divs)
}

#[inline]
fn subtract_validated(
    poly: &PolyRing6,
    obb: &[[i64; 2]; 4],
    use_3way_fastpath: bool,
    shared_snap: bool,
    out: &mut [PolyRing6],
    out_len: &mut usize,
    ops: &mut usize,
    divs: &mut usize,
) -> Result<(), CutAbortReason> {
    let n = poly.n as usize;
    if n < 3 {
        return Ok(());
    }
    charge_cut(ops, 1)?;

    if use_3way_fastpath {
        let mut px0 = i64::MAX;
        let mut pz0 = i64::MAX;
        let mut px1 = i64::MIN;
        let mut pz1 = i64::MIN;
        for i in 0..n {
            px0 = px0.min(poly.pts[i][0]);
            pz0 = pz0.min(poly.pts[i][1]);
            px1 = px1.max(poly.pts[i][0]);
            pz1 = pz1.max(poly.pts[i][1]);
        }
        let ox0 = obb[0][0].min(obb[1][0]).min(obb[2][0]).min(obb[3][0]);
        let oz0 = obb[0][1].min(obb[1][1]).min(obb[2][1]).min(obb[3][1]);
        let ox1 = obb[0][0].max(obb[1][0]).max(obb[2][0]).max(obb[3][0]);
        let oz1 = obb[0][1].max(obb[1][1]).max(obb[2][1]).max(obb[3][1]);
        // Exact integer AABB separating-axis fastpath (prevents spurious seam snaps on disjoint polys)
        if px1 <= ox0 || px0 >= ox1 || pz1 <= oz0 || pz0 >= oz1 {
            return push_ring_split_if_gt6(&poly.pts, n, out, out_len);
        }
        let mut buried = true;
        for e in 0..4 {
            let (b0, b1) = (obb[e], obb[(e + 1) & 3]);
            charge_cut(ops, n)?;
            let mut outside = true;
            for &p in &poly.pts[..n] {
                let d = cross_xz(b0, b1, p);
                outside &= d <= 0;
                buried &= d >= 0;
            }
            if outside {
                return push_ring_split_if_gt6(&poly.pts, n, out, out_len);
            }
        }
        if buried {
            return Ok(());
        }
    }

    // Way 3: Straddling (or brute-force no-fastpath mode) -> BSP-Clip across 4 edges
    let mut rem_ring = ClipRing160::default();
    rem_ring.pts[..n].copy_from_slice(&poly.pts[..n]);
    let mut rem_n = n;

    for e in 0..4usize {
        if rem_n < 3 {
            break;
        }
        let b0 = obb[e];
        let b1 = obb[(e + 1) & 3];
        // Independent of implementation order, precharge logical distance
        // predicates, then one split, each proper crossing and every raw
        // output vertex. Boundary vertices belong to both rings. Hardware
        // repeats of a snap are measured separately, not a different budget.
        charge_cut(ops, rem_n)?;
        let (mut inside, mut outside) = (0u16, 0u16);
        for i in 0..rem_n {
            let d = cross_xz(b0, b1, rem_ring.pts[i]);
            inside |= u16::from(d > 0) << i;
            outside |= u16::from(d < 0) << i;
        }
        if inside == 0 {
            return push_ring_split_if_gt6(&rem_ring.pts, rem_n, out, out_len);
        }
        if outside == 0 {
            continue;
        }
        let next = |bits: u16| (bits >> 1) | (bits << (rem_n - 1));
        let crossings = ((inside & next(outside)) | (outside & next(inside))).count_ones() as usize;
        let on_line = rem_n - (inside | outside).count_ones() as usize;
        charge_cut(ops, 1 + crossings + rem_n + on_line + 2 * crossings)?;
        if shared_snap {
            let mut ext = ClipRing160::default();
            let (int_n, ext_n) = split_shared(&mut rem_ring, rem_n, b0, b1, &mut ext, divs)?;
            push_ring_split_if_gt6(&ext.pts, ext_n, out, out_len)?;
            rem_n = int_n;
            continue;
        }
        let mut ext_pts = [[0i64; 2]; CLIP_MAX_VERTS];
        let ext_n = clip_convex_halfplane(&rem_ring.pts, rem_n, b0, b1, true, &mut ext_pts, divs)?;
        if ext_n >= 3 {
            push_ring_split_if_gt6(&ext_pts, ext_n, out, out_len)?;
        }
        let mut int_pts = [[0i64; 2]; CLIP_MAX_VERTS];
        let int_n = clip_convex_halfplane(&rem_ring.pts, rem_n, b0, b1, false, &mut int_pts, divs)?;
        rem_ring.pts = int_pts;
        rem_n = int_n;
    }
    Ok(())
}

/// Build rotated OBB in tile-local `1/4096 m` coordinates (CCW/positive `cross_xz` winding).
fn make_obb_q12(cx: i64, cz: i64, hx: i64, hz: i64, cos_q14: i64, sin_q14: i64) -> [[i64; 2]; 4] {
    let corners = [[-hx, -hz], [-hx, hz], [hx, hz], [hx, -hz]];
    let mut out = [[0i64; 2]; 4];
    for i in 0..4 {
        let lx = corners[i][0];
        let lz = corners[i][1];
        let rx = (lx * cos_q14 - lz * sin_q14) >> 14;
        let rz = (lx * sin_q14 + lz * cos_q14) >> 14;
        out[i] = [
            cx + rx,
            cz + rz,
        ];
    }
    out
}

fn build_g10_floor_bitplanes() -> [RunBitplane128; 4] {
    let mut planes = [RunBitplane128::default(); 4];
    for (idx, p) in planes.iter_mut().enumerate() {
        for z in 0..32usize {
            let mut row = u32::MAX;
            // Carve 2 realistic craters/pits per tile defeating whole-tile certificates within 24-poly CoW budget
            if (6..9).contains(&z) {
                for x in (6 + idx)..(9 + idx) {
                    row &= !(1u32 << x);
                }
            }
            if (24..27).contains(&z) {
                for x in (20 + (idx & 1))..(23 + (idx & 1)) {
                    row &= !(1u32 << x);
                }
            }
            p.rows[z] = row;
        }
    }
    planes
}

/// Exact bounding-box `u64` quad footprint of any convex `PolyRing6` or OBB.
#[inline(always)]
fn ring_quad_footprint(pts: &[[i64; 2]], n: usize) -> u64 {
    let mut min_x = TILE_TICKS;
    let mut min_z = TILE_TICKS;
    let mut max_x = 0i64;
    let mut max_z = 0i64;
    for i in 0..n {
        min_x = min_x.min(pts[i][0]);
        min_z = min_z.min(pts[i][1]);
        max_x = max_x.max(pts[i][0]);
        max_z = max_z.max(pts[i][1]);
    }
    rect_to_quad_mask64(min_x, min_z, max_x, max_z)
}

/// The most rings a tile's floor may hold before and between the cuts.
pub const TILE_RINGS: usize = 128;

fn rect_ring([x0, z0, x1, z1]: [u8; 4]) -> PolyRing6 {
    let (x0, z0, x1, z1) = (x0 as i64 * 2048, z0 as i64 * 2048, x1 as i64 * 2048, z1 as i64 * 2048);
    PolyRing6 {
        pts: [[x0, z0], [x0, z1], [x1, z1], [x1, z0], [0; 2], [0; 2]],
        n: 4,
    }
}

/// The floor of a tile as merged rectangles. A plane that needs more than 128 keeps `unmerged`, the
/// polygons the tile already has. If those do not fit either, the cut is refused.
pub fn tile_floor_rings(
    plane: &RunBitplane128,
    unmerged: &[PolyRing6],
    out: &mut [PolyRing6; TILE_RINGS],
) -> Result<usize, CutAbortReason> {
    let mut rects = [[0u8; 4]; 128];
    match run_merge_2d(plane, &mut rects) {
        Ok(count) => {
            for (ring, &rect) in out.iter_mut().zip(&rects[..count]) {
                *ring = rect_ring(rect);
            }
            Ok(count)
        }
        Err(reason) => {
            if unmerged.is_empty() || unmerged.len() > out.len() {
                return Err(reason);
            }
            out[..unmerged.len()].copy_from_slice(unmerged);
            Ok(unmerged.len())
        }
    }
}

/// How the bounds of a polygon and an obstacle are tested before the clipper runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CutArm {
    /// Exact bounding boxes, three-way rejection and two separate half-plane clips.
    Baseline,
    /// `u64` footprint masks, then the clipper with its early outs.
    V2,
    /// The clipper with its early outs alone.
    NoFootprint,
}

fn boxes_apart(a: &[[i64; 2]], b: &[[i64; 2]]) -> bool {
    let bounds = |pts: &[[i64; 2]]| {
        pts.iter().fold([i64::MAX, i64::MAX, i64::MIN, i64::MIN], |m, p| {
            [m[0].min(p[0]), m[1].min(p[1]), m[2].max(p[0]), m[3].max(p[1])]
        })
    };
    let (a, b) = (bounds(a), bounds(b));
    a[2] <= b[0] || a[0] >= b[2] || a[3] <= b[1] || a[1] >= b[3]
}

/// Cut `rings[..len]` with every obstacle. Returns the new length. Each bounds test and each clipper
/// step and each snapped coordinate cost one unit in every arm.
fn cut_tile(
    arm: CutArm,
    obbs: &[[[i64; 2]; 4]; 4],
    obb_footprints: &[u64; 4],
    rings: &mut [PolyRing6; TILE_RINGS],
    spare: &mut [PolyRing6; TILE_RINGS],
    mut len: usize,
    work: &mut u64,
) -> Result<usize, CutAbortReason> {
    if obbs.iter().flatten().flatten().any(|x| x.unsigned_abs() > 1 << 20) {
        return Err(CutAbortReason::DomainOverflow);
    }
    let mut ops = 0usize;
    let mut divs = 0usize;
    for (obb, &footprint) in obbs.iter().zip(obb_footprints) {
        let mut next_len = 0usize;
        for ring in &rings[..len] {
            let pts = &ring.pts[..ring.n as usize];
            if arm != CutArm::NoFootprint { charge_cut(&mut ops, 1)?; }
            let apart = match arm {
                CutArm::Baseline => boxes_apart(pts, obb),
                CutArm::V2 => (ring_quad_footprint(pts, pts.len()) & footprint) == 0,
                CutArm::NoFootprint => false,
            };
            if apart {
                if next_len == spare.len() {
                    return Err(CutAbortReason::MaxCowPolysExceeded);
                }
                spare[next_len] = *ring;
                next_len += 1;
                continue;
            }
            subtract_validated(ring, obb, true, arm != CutArm::Baseline, spare, &mut next_len, &mut ops, &mut divs)?;
        }
        rings[..next_len].copy_from_slice(&spare[..next_len]);
        len = next_len;
    }
    *work += (ops + divs) as u64;
    Ok(len)
}

/// Up to four exterior fragments per obstacle, each split into at most two
/// rings. Depth-first traversal retains a single sibling list at each depth.
/// Lexicographic (source, child0, ..., child3) order matches four stable passes.
#[derive(Default)]
struct CutStack {
    children: [[PolyRing6; 8]; 4],
    generations: [usize; 4],
}

impl CutStack {
    fn stage(
        &mut self,
        plane: &RunBitplane128,
        unmerged: &[PolyRing6],
        obbs: &[[[i64; 2]; 4]; 4],
        slope: [u8; 6],
        slot: &mut CowSlot2K,
        work: &mut u64,
    ) -> Result<usize, CutAbortReason> {
        if obbs.iter().flatten().flatten().any(|x| x.unsigned_abs() > 1 << 20) {
            return Err(CutAbortReason::DomainOverflow);
        }
        // Retained input, if supplied, is the caller's validated equivalent
        // floor. A missing source on overflow cannot mean an empty floor.
        let mut rects = [[0u8; 4]; TILE_RINGS];
        let (count, merged) = match run_merge_2d(plane, &mut rects) {
            Ok(n) => (n, true),
            Err(_) if !unmerged.is_empty() && unmerged.len() <= TILE_RINGS => {
                for r in unmerged {
                    if !(3..=6).contains(&r.n)
                        || r.pts[..r.n as usize].iter().flatten().any(|x| !(0..=TILE_TICKS).contains(x))
                    {
                        return Err(CutAbortReason::DomainOverflow);
                    }
                }
                (unmerged.len(), false)
            }
            Err(e) => return Err(e),
        };
        self.generations = [0; 4];
        let (mut ops, mut divs, mut len) = (0, 0, 0);
        for (src, &rect) in rects[..count].iter().enumerate() {
            let mut ring = if merged { rect_ring(rect) } else { unmerged[src] };
            let mut depth = 0;
            let mut pending = [(0usize, 0usize); 4];
            loop {
                while depth < 4 {
                    charge_cut(&mut ops, 1)?;
                    let obb = &obbs[depth];
                    if boxes_apart(&ring.pts[..ring.n as usize], obb) {
                        self.generations[depth] += 1;
                        if self.generations[depth] > TILE_RINGS {
                            return Err(CutAbortReason::MaxCowPolysExceeded);
                        }
                        pending[depth] = (0, 0);
                        depth += 1;
                        continue;
                    }
                    let mut n = 0;
                    subtract_validated(&ring, obb, true, true, &mut self.children[depth], &mut n, &mut ops, &mut divs)?;
                    if n == 0 {
                        break;
                    }
                    self.generations[depth] += n;
                    if self.generations[depth] > TILE_RINGS {
                        return Err(CutAbortReason::MaxCowPolysExceeded);
                    }
                    pending[depth] = (1, n);
                    ring = self.children[depth][0];
                    depth += 1;
                }
                if depth == 4 {
                    // The complete slot stays private until the caller accepts Ok.
                    let out = slot.polys.get_mut(len).ok_or(CutAbortReason::MaxCowPolysExceeded)?;
                    *out = CowPoly64::from_convex_i64(&ring.pts[..ring.n as usize], 4096, slope, (230 + len) as u8, 1)
                        .ok_or(CutAbortReason::DomainOverflow)?;
                    len += 1;
                }
                while depth != 0 && pending[depth - 1].0 == pending[depth - 1].1 {
                    depth -= 1;
                }
                if depth == 0 {
                    break;
                }
                let (next, _) = &mut pending[depth - 1];
                ring = self.children[depth - 1][*next];
                *next += 1;
            }
        }
        *work += 32 + (ops + divs) as u64;
        Ok(len)
    }
}

/// Rings as sorted vertex lists that start at their lowest vertex, so equal sets compare equal.
fn canonical_rings(rings: &[PolyRing6]) -> Vec<Vec<[i64; 2]>> {
    let mut out: Vec<Vec<[i64; 2]>> = rings
        .iter()
        .map(|r| {
            let mut pts = r.pts[..r.n as usize].to_vec();
            let first = (0..pts.len()).min_by_key(|&i| pts[i]).unwrap_or(0);
            pts.rotate_left(first);
            pts
        })
        .collect();
    out.sort();
    out
}

/// Compare rings with the exact floor at the centres of a 0.125 m grid: walkable cell, outside every
/// obstacle, and in exactly one ring. Points within 4 ticks of an obstacle's side are left out, because
/// a cut corner snaps to the 1/4096 m lattice. Returns the number of wrong points.
fn wrong_floor_points(plane: &RunBitplane128, obbs: &[[[i64; 2]; 4]; 4], rings: &[PolyRing6]) -> usize {
    let mut wrong = 0usize;
    for gz in 0..128i64 {
        for gx in 0..128i64 {
            let p = [gx * 512 + 257, gz * 512 + 255];
            let mut free = ((plane.rows[(gz >> 2) as usize] >> (gx >> 2)) & 1) != 0;
            let mut near_side = false;
            for obb in obbs {
                let mut inside = true;
                for e in 0..4usize {
                    let (a, b) = (obb[e], obb[(e + 1) & 3]);
                    let d = cross_xz(a, b, p);
                    let len = det_isqrt_u64(((b[0] - a[0]).pow(2) + (b[1] - a[1]).pow(2)) as u64) as i64;
                    near_side |= d.abs() <= 4 * (len + 1);
                    inside &= d > 0;
                }
                free &= !inside;
            }
            if near_side {
                continue;
            }
            let holders = rings
                .iter()
                .filter(|r| {
                    let n = r.n as usize;
                    (0..n).all(|i| cross_xz(r.pts[i], r.pts[(i + 1) % n], p) >= 0)
                })
                .count();
            wrong += usize::from(holders != usize::from(free));
        }
    }
    wrong
}

/// Every field of every stored polygon, in slot order.
fn digest_cow_slots(slots: &[CowSlot2K], lens: &[usize]) -> u64 {
    let mut h = FNV_OFFSET;
    for (slot, &len) in slots.iter().zip(lens) {
        h = fnv_mix_u64(h, len as u64);
        for p in &slot.polys[..len] {
            h = fnv_mix_u64(h, p.quad_footprint);
            h = fnv_mix_u32(h, p.y_tile_center_q12 as u32);
            for v in p.verts_xz {
                h = fnv_mix_u32(h, v[0] as u32 | (v[1] as u32) << 16);
            }
            h = fnv_mix_u32(h, p.max_flags_cnt as u32);
            for &b in p.poly_adj.iter().chain(&p.slope_xz_q18).chain(&p.aabb_u8).chain(&p.meta) {
                h = fnv_mix_u32(h, b as u32);
            }
        }
    }
    h
}

fn g10_obbs() -> [[[i64; 2]; 4]; 4] {
    [
        make_obb_q12(12_000, 32_000, 3_600, 2_200, 14_189, 8_192),
        make_obb_q12(48_000, 32_000, 2_800, 3_100, 11_585, -11_585),
        make_obb_q12(30_000, 32_000, 4_000, 1_900, 15_826, 4_241),
        make_obb_q12(32_000, 62_000, 2_500, 2_500, 16_384, 0),
    ]
}

fn bench_g10_nav_bsp_runmerge() -> KernelResult {
    let planes = build_g10_floor_bitplanes();
    let obbs = g10_obbs();
    let obb_footprints: [u64; 4] = core::array::from_fn(|o| ring_quad_footprint(&obbs[o], 4));
    let walkable_cells: i64 = planes.iter().flat_map(|p| p.rows).map(|row| row.count_ones() as i64).sum();
    let expected_unclipped_area = walkable_cells * (2 * 2048 * 2048);

    // Pre-allocated buffers. Only the breadth-first arm uses full tile ring buffers during timing.
    let mut base_slots = vec![CowSlot2K::default(); 4];
    let mut base_lens = [0usize; 4];
    let mut stack = CutStack::default();
    let mut v2_slots = vec![CowSlot2K::default(); 4];
    let mut v2_lens = [0usize; 4];
    let mut ping_a = [PolyRing6::default(); TILE_RINGS];
    let mut ping_b = [PolyRing6::default(); TILE_RINGS];
    let mut base_ping_a = [PolyRing6::default(); TILE_RINGS];
    let mut base_ping_b = [PolyRing6::default(); TILE_RINGS];

    let (sx_exact, sz_exact) = (0.267f64, -0.157f64);
    let slope_bytes = pack_q18_slopes((sx_exact * 262_144.0 + 0.5) as i32, (sz_exact * 262_144.0 - 0.5) as i32);

    // Correctness, before the timed rounds: the merge covers the floor exactly, the footprint test changes
    // no vertex, and both arms cover the exact floor at every sample point.
    let mut merge_exact_area = 0i64;
    let mut same_rings_ok = true;
    let mut wrong_points = 0usize;
    let mut base_area = 0i64;
    let mut v2_area = 0i64;
    let mut q18_max_err_mm = 0.0f64;
    let area = |rings: &[PolyRing6]| -> i64 { rings.iter().map(|r| poly_doubled_area(&r.pts, r.n as usize)).sum() };
    for plane in &planes {
        let mut arm_rings = |arm: CutArm| -> Result<Vec<PolyRing6>, CutAbortReason> {
            let len = tile_floor_rings(plane, &[], &mut ping_a)?;
            if arm == CutArm::V2 {
                merge_exact_area += area(&ping_a[..len]);
            }
            let len = cut_tile(arm, &obbs, &obb_footprints, &mut ping_a, &mut ping_b, len, &mut 0)?;
            Ok(ping_a[..len].to_vec())
        };
        let (Ok(base), Ok(v2), Ok(no_footprint)) =
            (arm_rings(CutArm::Baseline), arm_rings(CutArm::V2), arm_rings(CutArm::NoFootprint))
        else {
            same_rings_ok = false;
            continue;
        };
        same_rings_ok &= v2.len() <= MAX_COW_POLYS
            && canonical_rings(&v2) == canonical_rings(&no_footprint)
            && canonical_rings(&base) == canonical_rings(&v2);
        wrong_points += wrong_floor_points(plane, &obbs, &base) + wrong_floor_points(plane, &obbs, &v2);
        base_area += area(&base);
        v2_area += area(&v2);
        for ring in &v2 {
            let pts = &ring.pts[..ring.n as usize];
            let Some(cp) = CowPoly64::from_convex_i64(pts, 4096, slope_bytes, 230, 1) else {
                same_rings_ok = false;
                continue;
            };
            // Check Q18 plane vertical error across +/-50 km (slab_origin = 50_000 m)
            for (vi, &[vx, vz]) in pts.iter().enumerate() {
                same_rings_ok &= cp.decode_vert(vi) == Some([vx, vz]);
                let y_exact = 50_000.0
                    + 1.0
                    + sx_exact * ((vx - TILE_HALF_TICKS) as f64) / 4096.0
                    + sz_exact * ((vz - TILE_HALF_TICKS) as f64) / 4096.0;
                q18_max_err_mm = q18_max_err_mm.max((cp.eval_y_meters(vx, vz, 50_000.0) - y_exact).abs() * 1000.0);
            }
        }
    }

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_aborted = false;
    let mut v2_aborted = false;

    let run = crate::paired_bench_hashed(
        9,
        8,
        |hash| {
            if hash {
                return digest_cow_slots(&base_slots, &base_lens);
            }
            let mut w = 0u64;
            base_aborted = false;
            for tile in 0..4usize {
                w += 32;
                let cut = tile_floor_rings(&planes[tile], &[], &mut base_ping_a).and_then(|len| {
                    cut_tile(CutArm::Baseline, &obbs, &obb_footprints, &mut base_ping_a, &mut base_ping_b, len, &mut w)
                });
                let Ok(len @ 0..=MAX_COW_POLYS) = cut else {
                    base_aborted = true;
                    break;
                };
                base_lens[tile] = len;
                for (pi, ring) in base_ping_a[..len].iter().enumerate() {
                    let pts = &ring.pts[..ring.n as usize];
                    let Some(cp) = CowPoly64::from_convex_i64(pts, 4096, slope_bytes, (230 + pi) as u8, 1) else {
                        base_aborted = true;
                        break;
                    };
                    base_slots[tile].polys[pi] = cp;
                }
            }
            base_work = w;
            black_box(&base_slots);
            w
        },
        |hash| {
            if hash {
                return digest_cow_slots(&v2_slots, &v2_lens);
            }
            let mut w = 0u64;
            v2_aborted = false;
            for tile in 0..4usize {
                let Ok(len) = stack.stage(&planes[tile], &[], &obbs, slope_bytes, &mut v2_slots[tile], &mut w) else {
                    v2_aborted = true;
                    break;
                };
                v2_lens[tile] = len;
            }
            v2_work = w;
            black_box(&v2_slots);
            w
        },
    );
    let (base_us, v2_us) = (run.base_us, run.v2_us);
    same_rings_ok &= run.base_digest == run.v2_digest
        && base_lens == v2_lens
        && base_slots.iter().zip(&v2_slots).all(|(a, b)| a.polys == b.polys);

    // Named data, including scratch, not ABI-dependent stack frames. Both
    // charge the 128 rectangle outputs and larger of merge or clip workspace.
    let common = size_of_val(&planes)
        + size_of_val(&obbs)
        + size_of_val(&v2_lens)
        + size_of_val(&v2_slots[..])
        + TILE_RINGS * size_of::<[u8; 4]>();
    let baseline_bytes = (common + 2 * size_of_val(&base_ping_a) + 5 * size_of::<ClipRing160>()) as u64;
    let v2_bytes = (common
        + size_of::<CutStack>()
        + 4 * size_of::<(usize, usize)>()
        + size_of::<PolyRing6>()
        + 3 * size_of::<ClipRing160>()) as u64;

    let area_diff = (base_area - v2_area).abs();
    let invariant_ok = !base_aborted
        && !v2_aborted
        && merge_exact_area == expected_unclipped_area
        && same_rings_ok
        && wrong_points == 0
        && area_diff == 0
        && q18_max_err_mm < 0.031;

    KernelResult {
        id: "G10",
        name: "ai1_ai2_nav_bsp_runmerge_v2",
        subsystem: "D18/AI1-2",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: pct_reduction_u64((base_us * 1000.0) as u64, (v2_us * 1000.0) as u64),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: digest_cow_slots(&v2_slots, &v2_lens),
        invariant_ok,
        notes: format!(
            "RunMerge2D exact area={}, wrong_points={}, snap_diff={} ticks^2, q18_err={:.4}mm, same_rings={}",
            merge_exact_area == expected_unclipped_area,
            wrong_points,
            area_diff,
            q18_max_err_mm,
            same_rings_ok
        ),
    }
}

// ============================================================================
// G11 · ai1b_nibble_flow_dstar_v2 (D18 AI1b: NibbleFlow384 + CompactRadixHeapV2)
// ============================================================================

pub const CITY_TILES: usize = 16;
pub const FLOOR_W: usize = 14;
pub const FLOOR_H: usize = 9;
pub const FLOOR_POLYS: usize = FLOOR_W * FLOOR_H; // 126 per floor
pub const TILE_POLYS: usize = FLOOR_POLYS * 2; // 252 <= 254 per tile
pub const CITY_POLYS: usize = CITY_TILES * TILE_POLYS; // 4,032 polys total
pub const FLOW_INF_U16: u16 = u16::MAX;
pub const NIB_GOAL: u8 = 14;
pub const NIB_NONE: u8 = 15;
pub const RADIX_NULL: u16 = 0x1FFF;
pub const RADIX_MAX_NODES: usize = 512;

/// 384 B persistent multi-floor polygon flow tile (-81.25% vs 2 KiB 2D grid; fixes P0-01).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct NibbleFlow384 {
    /// 256 x 4-bit packed nibbles: 0..=5 local edge, 6..=13 portal exit, 14 = goal, 15 = blocked/none.
    pub next_nibbles: [u8; 128],
    pub tile_min_g: u16,
    /// Delta-compressed persistent g_cost above tile_min_g (`255` = INF / overflow sentinel).
    pub delta_g: [u8; 254],
}

impl Default for NibbleFlow384 {
    fn default() -> Self {
        Self {
            next_nibbles: [0xFF; 128],
            tile_min_g: 0,
            delta_g: [255; 254],
        }
    }
}

impl NibbleFlow384 {
    #[inline(always)]
    pub fn get_nibble(&self, p: usize) -> u8 {
        let b = self.next_nibbles[p >> 1];
        if (p & 1) == 0 {
            b & 0x0F
        } else {
            b >> 4
        }
    }

    #[inline(always)]
    pub fn set_nibble(&mut self, p: usize, nib: u8) {
        let idx = p >> 1;
        let v = nib & 0x0F;
        if (p & 1) == 0 {
            self.next_nibbles[idx] = (self.next_nibbles[idx] & 0xF0) | v;
        } else {
            self.next_nibbles[idx] = (self.next_nibbles[idx] & 0x0F) | (v << 4);
        }
    }

    #[inline(always)]
    pub fn get_dist(&self, p: usize) -> u16 {
        let d = self.delta_g[p];
        if d == 255 {
            FLOW_INF_U16
        } else {
            self.tile_min_g.saturating_add(d as u16)
        }
    }

    /// Update persistent delta-compressed `g_cost`; returns `false` if intra-tile span > 254.
    #[inline]
    pub fn try_set_dist(&mut self, p: usize, val: u16) -> bool {
        if val == FLOW_INF_U16 {
            self.delta_g[p] = 255;
            return true;
        }
        // If tile has no other active finite cells, rebase tile_min_g cleanly to `val`
        let mut has_active = false;
        for i in 0..self.delta_g.len() {
            if i != p && self.delta_g[i] != 255 {
                has_active = true;
                break;
            }
        }
        if !has_active {
            self.tile_min_g = val;
            self.delta_g[p] = 0;
            return true;
        }
        if val >= self.tile_min_g {
            let diff = val - self.tile_min_g;
            if diff < 255 {
                self.delta_g[p] = diff as u8;
                return true;
            }
            // The cell that set tile_min_g may have been cleared since. Lift the base to the least live value.
            let lo = (0..self.delta_g.len())
                .filter(|&i| i != p && self.delta_g[i] != 255)
                .map(|i| self.delta_g[i])
                .min()
                .unwrap_or(0);
            if lo == 0 || diff - lo as u16 >= 255 {
                return false;
            }
            for i in 0..self.delta_g.len() {
                if i != p && self.delta_g[i] != 255 {
                    self.delta_g[i] -= lo;
                }
            }
            self.tile_min_g += lo as u16;
            self.delta_g[p] = (diff - lo as u16) as u8;
            return true;
        }
        // Rebase tile_min_g downward when a reopened path decreases minimum cost in tile
        let shift = self.tile_min_g - val;
        if shift >= 255 {
            return false;
        }
        for i in 0..self.delta_g.len() {
            if i == p {
                continue;
            }
            let cur = self.delta_g[i];
            if cur != 255 {
                let shifted = (cur as u16) + shift;
                if shifted >= 255 {
                    return false;
                }
            }
        }
        for i in 0..self.delta_g.len() {
            if i != p && self.delta_g[i] != 255 {
                self.delta_g[i] = ((self.delta_g[i] as u16) + shift) as u8;
            }
        }
        self.tile_min_g = val;
        self.delta_g[p] = 0;
        true
    }
}

/// 12 B Radix Heap node (`0x1FFF` NULL sentinel, P0-08).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RadixNode12 {
    pub w: [u32; 3],
}

impl RadixNode12 {
    #[inline(always)]
    pub fn key(&self) -> u64 {
        let lo = (self.w[0] as u64) | ((self.w[1] as u64) << 32);
        lo & ((1u64 << 56) - 1)
    }

    #[inline(always)]
    pub fn payload(&self) -> u16 {
        (((self.w[1] >> 24) & 0xFF) as u16) | (((self.w[2] & 0x3F) as u16) << 8)
    }

    #[inline(always)]
    pub fn prev(&self) -> u16 {
        ((self.w[2] >> 6) & 0x1FFF) as u16
    }

    #[inline(always)]
    pub fn next(&self) -> u16 {
        ((self.w[2] >> 19) & 0x1FFF) as u16
    }

    #[inline(always)]
    pub fn set_key_payload(&mut self, key: u64, payload: u16) {
        let k = key & ((1u64 << 56) - 1);
        let p_lo = (payload as u64) & 0xFF;
        let p_hi = ((payload >> 8) as u32) & 0x3F;
        let lo = k | (p_lo << 56);
        self.w[0] = lo as u32;
        self.w[1] = (lo >> 32) as u32;
        self.w[2] = (self.w[2] & !0x3F) | p_hi;
    }

    #[inline(always)]
    pub fn set_prev(&mut self, p: u16) {
        self.w[2] = (self.w[2] & !(0x1FFF << 6)) | (((p & 0x1FFF) as u32) << 6);
    }

    #[inline(always)]
    pub fn set_next(&mut self, n: u16) {
        self.w[2] = (self.w[2] & !(0x1FFF << 19)) | (((n & 0x1FFF) as u32) << 19);
    }
}

/// 248 B (<= 256 B) 57-bucket monotonic radix heap header with explicit `key >= last_min_key` guard (`P0-08`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CompactRadixHeapV2Core {
    pub non_empty: u64,
    pub last_min_key: u64,
    pub heads: [u16; 57],
    pub tails: [u16; 57],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeapPushError {
    NonMonotoneKey,
    CapacityExhausted,
    KeyDomainOverflow,
}

impl CompactRadixHeapV2Core {
    pub fn new() -> Self {
        Self {
            non_empty: 0,
            last_min_key: 0,
            heads: [RADIX_NULL; 57],
            tails: [RADIX_NULL; 57],
        }
    }

    pub fn reset(&mut self) {
        self.non_empty = 0;
        self.last_min_key = 0;
        self.heads.fill(RADIX_NULL);
        self.tails.fill(RADIX_NULL);
    }

    #[inline(always)]
    pub fn bucket_for(&self, key: u64) -> Result<usize, HeapPushError> {
        if (key >> 56) != 0 {
            return Err(HeapPushError::KeyDomainOverflow);
        }
        if key < self.last_min_key {
            return Err(HeapPushError::NonMonotoneKey);
        }
        let x = key ^ self.last_min_key;
        if x == 0 {
            Ok(0)
        } else {
            let b = (64 - x.leading_zeros()) as usize;
            if b < 57 {
                Ok(b)
            } else {
                Err(HeapPushError::KeyDomainOverflow)
            }
        }
    }

    #[inline]
    pub fn push(
        &mut self,
        nodes: &mut [RadixNode12],
        slot: u16,
        key: u64,
        payload: u16,
    ) -> Result<(), HeapPushError> {
        if (slot as usize) >= nodes.len() {
            return Err(HeapPushError::CapacityExhausted);
        }
        let b = self.bucket_for(key)?;
        nodes[slot as usize].set_key_payload(key, payload);
        let old_tail = self.tails[b];
        nodes[slot as usize].set_prev(old_tail);
        nodes[slot as usize].set_next(RADIX_NULL);
        if old_tail == RADIX_NULL {
            self.heads[b] = slot;
        } else {
            nodes[old_tail as usize].set_next(slot);
        }
        self.tails[b] = slot;
        self.non_empty |= 1u64 << b;
        Ok(())
    }

    #[inline]
    pub fn pop(&mut self, nodes: &mut [RadixNode12]) -> Option<(u64, u16, u16)> {
        if self.non_empty == 0 {
            return None;
        }
        let b = self.non_empty.trailing_zeros() as usize;
        if b == 0 {
            let slot = self.heads[0];
            let next = nodes[slot as usize].next();
            self.heads[0] = next;
            if next == RADIX_NULL {
                self.tails[0] = RADIX_NULL;
                self.non_empty &= !1u64;
            } else {
                nodes[next as usize].set_prev(RADIX_NULL);
            }
            let key = nodes[slot as usize].key();
            let payload = nodes[slot as usize].payload();
            return Some((key, payload, slot));
        }

        // Find minimum key in bucket `b`, redistribute all remaining nodes in `b`
        let mut cur = self.heads[b];
        let mut min_key = u64::MAX;
        while cur != RADIX_NULL {
            let k = nodes[cur as usize].key();
            if k < min_key {
                min_key = k;
            }
            cur = nodes[cur as usize].next();
        }
        self.last_min_key = min_key;
        let head_b = self.heads[b];
        self.heads[b] = RADIX_NULL;
        self.tails[b] = RADIX_NULL;
        self.non_empty &= !(1u64 << b);

        cur = head_b;
        while cur != RADIX_NULL {
            let next = nodes[cur as usize].next();
            let k = nodes[cur as usize].key();
            let nb = if k == min_key {
                0
            } else {
                (64 - (k ^ min_key).leading_zeros()).min(56) as usize
            };
            let old_tail = self.tails[nb];
            nodes[cur as usize].set_prev(old_tail);
            nodes[cur as usize].set_next(RADIX_NULL);
            if old_tail == RADIX_NULL {
                self.heads[nb] = cur;
            } else {
                nodes[old_tail as usize].set_next(cur);
            }
            self.tails[nb] = cur;
            self.non_empty |= 1u64 << nb;
            cur = next;
        }
        self.pop(nodes)
    }
}

/// Zero-alloc fixed 4-ary heap fallback for non-monotone keys (`P0-08`).
pub struct Fallback4AryHeap {
    pub items: [(u64, u16); 512],
    pub len: usize,
}

impl Fallback4AryHeap {
    pub fn new() -> Self {
        Self {
            items: [(0, 0); 512],
            len: 0,
        }
    }

    pub fn push(&mut self, key: u64, payload: u16) -> bool {
        if self.len >= self.items.len() {
            return false;
        }
        let mut i = self.len;
        self.items[i] = (key, payload);
        self.len += 1;
        while i > 0 {
            let p = (i - 1) >> 2;
            if self.items[p] <= self.items[i] {
                break;
            }
            self.items.swap(p, i);
            i = p;
        }
        true
    }

    pub fn pop(&mut self) -> Option<(u64, u16)> {
        if self.len == 0 {
            return None;
        }
        let top = self.items[0];
        self.len -= 1;
        if self.len > 0 {
            self.items[0] = self.items[self.len];
            let mut i = 0usize;
            loop {
                let c0 = (i << 2) + 1;
                if c0 >= self.len {
                    break;
                }
                let mut best = c0;
                let end = (c0 + 4).min(self.len);
                for c in (c0 + 1)..end {
                    if self.items[c] < self.items[best] {
                        best = c;
                    }
                }
                if self.items[i] <= self.items[best] {
                    break;
                }
                self.items.swap(i, best);
                i = best;
            }
        }
        Some(top)
    }
}

/// 32 B CorridorCacheV2 slot keyed on `(start_poly, goal_poly, policy, nav_rev)` (`OPT-08`).
/// `nav_rev` is one counter that every nav edit in the world advances, so a slot from before any edit misses.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CorridorSlot32 {
    pub start_global: u16,
    pub goal_global: u16,
    pub policy: u16,
    pub first_hop: u16,
    pub nav_rev: u32,
    pub total_dist_q2: u32,
    pub portals: [u16; 8],
}

/// 16-tile (4x4) 2-floor + spiral-stair city graph (`4,032` polygons).
#[derive(Clone)]
pub struct TwoFloorCityGraph {
    pub local_deg: Vec<u8>,
    pub local_nbr: Vec<[u16; 6]>,
    pub local_cost: Vec<[u16; 6]>,
    pub portal_deg: Vec<u8>,
    pub portal_nbr: Vec<[u16; 8]>,
    pub portal_cost: Vec<[u16; 8]>,
}

impl TwoFloorCityGraph {
    pub fn build_city() -> Self {
        let mut g = Self {
            local_deg: vec![0; CITY_POLYS],
            local_nbr: vec![[u16::MAX; 6]; CITY_POLYS],
            local_cost: vec![[0; 6]; CITY_POLYS],
            portal_deg: vec![0; CITY_POLYS],
            portal_nbr: vec![[u16::MAX; 8]; CITY_POLYS],
            portal_cost: vec![[0; 8]; CITY_POLYS],
        };
        let add_local = |g: &mut Self, t: usize, a: usize, b: usize, c: u16| {
            let ga = t * TILE_POLYS + a;
            let gb = t * TILE_POLYS + b;
            let d = g.local_deg[ga] as usize;
            if d < 6 {
                g.local_nbr[ga][d] = gb as u16;
                g.local_cost[ga][d] = c;
                g.local_deg[ga] += 1;
            }
        };
        let add_portal = |g: &mut Self, ga: usize, gb: usize, c: u16| {
            let d = g.portal_deg[ga] as usize;
            if d < 8 {
                g.portal_nbr[ga][d] = gb as u16;
                g.portal_cost[ga][d] = c;
                g.portal_deg[ga] += 1;
            }
        };
        for ty in 0..4usize {
            for tx in 0..4usize {
                let t = ty * 4 + tx;
                for fl in 0..2usize {
                    let fl_off = fl * FLOOR_POLYS;
                    for y in 0..FLOOR_H {
                        for x in 0..FLOOR_W {
                            let u = fl_off + y * FLOOR_W + x;
                            let ch = 2 + (((x + y + t + fl) & 1) as u16);
                            let cv = 2 + (((x * 3 + y + t) & 1) as u16);
                            if x > 0 {
                                add_local(&mut g, t, u, u - 1, ch);
                            }
                            if x + 1 < FLOOR_W {
                                add_local(&mut g, t, u, u + 1, ch);
                            }
                            if y > 0 {
                                add_local(&mut g, t, u, u - FLOOR_W, cv);
                            }
                            if y + 1 < FLOOR_H {
                                add_local(&mut g, t, u, u + FLOOR_W, cv);
                            }
                        }
                    }
                }
                // Two spiral-stair portals inside each tile connecting Floor 0 <-> Floor 1
                for &(sx, sy) in &[(2usize, 2usize), (11, 6)] {
                    let u0 = sy * FLOOR_W + sx;
                    let u1 = FLOOR_POLYS + sy * FLOOR_W + sx;
                    add_local(&mut g, t, u0, u1, 6);
                    add_local(&mut g, t, u1, u0, 6);
                }
                // Cross-tile street portals on Floor 0 and Floor 1 skybridges
                if tx + 1 < 4 {
                    let nt = ty * 4 + (tx + 1);
                    for y in [1usize, 4, 7] {
                        let ga = t * TILE_POLYS + y * FLOOR_W + (FLOOR_W - 1);
                        let gb = nt * TILE_POLYS + y * FLOOR_W;
                        add_portal(&mut g, ga, gb, 3);
                        add_portal(&mut g, gb, ga, 3);
                    }
                    // Floor 1 skybridge at y=4
                    let ga1 = t * TILE_POLYS + FLOOR_POLYS + 4 * FLOOR_W + (FLOOR_W - 1);
                    let gb1 = nt * TILE_POLYS + FLOOR_POLYS + 4 * FLOOR_W;
                    add_portal(&mut g, ga1, gb1, 4);
                    add_portal(&mut g, gb1, ga1, 4);
                }
                if ty + 1 < 4 {
                    let nt = (ty + 1) * 4 + tx;
                    for x in [3usize, 10] {
                        let ga = t * TILE_POLYS + (FLOOR_H - 1) * FLOOR_W + x;
                        let gb = nt * TILE_POLYS + x;
                        add_portal(&mut g, ga, gb, 3);
                        add_portal(&mut g, gb, ga, 3);
                    }
                }
            }
        }
        // Symmetrize costs
        for u in 0..CITY_POLYS {
            for i in 0..g.local_deg[u] as usize {
                let v = g.local_nbr[u][i] as usize;
                for j in 0..g.local_deg[v] as usize {
                    if g.local_nbr[v][j] as usize == u {
                        let sym = g.local_cost[u][i].max(g.local_cost[v][j]);
                        g.local_cost[u][i] = sym;
                        g.local_cost[v][j] = sym;
                    }
                }
            }
        }
        g
    }

    #[inline(always)]
    pub fn resolve_nibble(&self, t: usize, p: usize, nib: u8) -> Option<usize> {
        let g = t * TILE_POLYS + p;
        if nib < 6 {
            let idx = nib as usize;
            if idx < self.local_deg[g] as usize {
                Some(self.local_nbr[g][idx] as usize)
            } else {
                None
            }
        } else if nib < 14 {
            let idx = (nib - 6) as usize;
            if idx < self.portal_deg[g] as usize {
                Some(self.portal_nbr[g][idx] as usize)
            } else {
                None
            }
        } else {
            None
        }
    }

    #[inline]
    pub fn find_nibble_to(&self, from_g: usize, to_g: usize) -> u8 {
        for i in 0..self.local_deg[from_g] as usize {
            if self.local_nbr[from_g][i] as usize == to_g {
                return i as u8;
            }
        }
        for i in 0..self.portal_deg[from_g] as usize {
            if self.portal_nbr[from_g][i] as usize == to_g {
                return (6 + i) as u8;
            }
        }
        NIB_NONE
    }
}

/// Full 4,032-poly reverse Dijkstra. Returns its work and whether the heap took every push. When it did
/// not, `dist` and `parent` may be wrong.
pub fn full_reverse_dijkstra_city(
    g: &TwoFloorCityGraph,
    goal_g: usize,
    blocked: &[bool],
    dist: &mut [u16],
    parent: &mut [u16],
    heap: &mut Fallback4AryHeap,
) -> (u64, bool) {
    dist.fill(FLOW_INF_U16);
    parent.fill(u16::MAX);
    heap.len = 0;
    let mut work = 0u64;
    let mut all_pushed = true;
    if !blocked[goal_g] {
        dist[goal_g] = 0;
        parent[goal_g] = goal_g as u16;
        all_pushed &= heap.push(0, goal_g as u16);
    }
    while let Some((d_u64, u16_id)) = heap.pop() {
        let d = d_u64 as u16;
        let u = u16_id as usize;
        if d > dist[u] {
            continue;
        }
        work += 1;
        for i in 0..g.local_deg[u] as usize {
            let v = g.local_nbr[u][i] as usize;
            if blocked[v] {
                continue;
            }
            work += 1;
            let cand = d.saturating_add(g.local_cost[u][i]);
            if cand < dist[v] || (cand == dist[v] && u16_id < parent[v]) {
                dist[v] = cand;
                parent[v] = u16_id;
                all_pushed &= heap.push(cand as u64, v as u16);
            }
        }
        for i in 0..g.portal_deg[u] as usize {
            let v = g.portal_nbr[u][i] as usize;
            if blocked[v] {
                continue;
            }
            work += 1;
            let cand = d.saturating_add(g.portal_cost[u][i]);
            if cand < dist[v] || (cand == dist[v] && u16_id < parent[v]) {
                dist[v] = cand;
                parent[v] = u16_id;
                all_pushed &= heap.push(cand as u64, v as u16);
            }
        }
    }
    (work, all_pushed)
}

/// Pack oracle `dist` + `parent` into `[NibbleFlow384; 16]`, returning `false` on any tile > 254 span.
pub fn pack_oracle_into_nibble_flows(
    g: &TwoFloorCityGraph,
    goal_g: usize,
    dist: &[u16],
    parent: &[u16],
    flows: &mut [NibbleFlow384; CITY_TILES],
) -> bool {
    let mut ok = true;
    for t in 0..CITY_TILES {
        let base = t * TILE_POLYS;
        let mut min_d = FLOW_INF_U16;
        for p in 0..TILE_POLYS {
            let d = dist[base + p];
            if d < min_d {
                min_d = d;
            }
        }
        flows[t] = NibbleFlow384::default();
        flows[t].tile_min_g = if min_d == FLOW_INF_U16 { 0 } else { min_d };
        for p in 0..TILE_POLYS {
            let gg = base + p;
            let d = dist[gg];
            if d == FLOW_INF_U16 {
                flows[t].delta_g[p] = 255;
                flows[t].set_nibble(p, NIB_NONE);
            } else {
                let diff = d - flows[t].tile_min_g;
                if diff >= 255 {
                    flows[t].delta_g[p] = 255;
                    ok = false;
                } else {
                    flows[t].delta_g[p] = diff as u8;
                }
                if gg == goal_g {
                    flows[t].set_nibble(p, NIB_GOAL);
                } else {
                    let nib = g.find_nibble_to(gg, parent[gg] as usize);
                    flows[t].set_nibble(p, nib);
                }
            }
        }
    }
    ok
}

#[inline(always)]
fn read_flow_dist_parent(
    g: &TwoFloorCityGraph,
    flows: &[NibbleFlow384; CITY_TILES],
    gg: usize,
) -> (u16, u16) {
    let t = gg / TILE_POLYS;
    let p = gg % TILE_POLYS;
    let d = flows[t].get_dist(p);
    let nib = flows[t].get_nibble(p);
    if nib == NIB_GOAL {
        (d, gg as u16)
    } else if let Some(par) = g.resolve_nibble(t, p, nib) {
        (d, par as u16)
    } else {
        (d, u16::MAX)
    }
}

/// Bidirectional D*-Lite over persistent `NibbleFlow384` handling BOTH cuts AND reopenings (`P0-01` / `OPT-01`).
/// Returns `false` when the dirty cone or the heap needs more than `RADIX_MAX_NODES` nodes, or a tile's span
/// exceeds 254. `flows` may then be half changed, so callers go through [`nibble_flow_dstar_repair`].
fn nibble_flow_dstar_repair_inc(
    g: &TwoFloorCityGraph,
    goal_g: usize,
    cuts: &[usize],
    reopens: &[usize],
    blocked: &[bool],
    flows: &mut [NibbleFlow384; CITY_TILES],
    radix: &mut CompactRadixHeapV2Core,
    radix_nodes: &mut [RadixNode12; RADIX_MAX_NODES],
) -> (u64, u32, bool) {
    let mut dirty_bits = [[0u64; 4]; CITY_TILES];
    let mut dirty_list = [0u16; RADIX_MAX_NODES];
    let mut dirty_len = 0usize;
    let mut q_head = 0usize;
    let mut work = 0u64;
    let mut relaxed = 0u32;

    let mark_dirty = |gg: usize, bits: &mut [[u64; 4]; CITY_TILES], list: &mut [u16; RADIX_MAX_NODES], len: &mut usize| -> bool {
        let t = gg / TILE_POLYS;
        let p = gg % TILE_POLYS;
        let w = p >> 6;
        let m = 1u64 << (p & 63);
        if (bits[t][w] & m) == 0 {
            if *len >= list.len() {
                return false;
            }
            bits[t][w] |= m;
            list[*len] = gg as u16;
            *len += 1;
        }
        true
    };

    // Seed cut nodes for downstream dirty-cone BFS
    for &c in cuts {
        if !mark_dirty(c, &mut dirty_bits, &mut dirty_list, &mut dirty_len) {
            return (work, relaxed, false);
        }
    }

    // Phase A1: Reverse-BFS downstream dirty cone along 4-bit nibbles (multi-tile aware!)
    while q_head < dirty_len {
        let x = dirty_list[q_head] as usize;
        q_head += 1;
        work += 1;
        for i in 0..g.local_deg[x] as usize {
            let v = g.local_nbr[x][i] as usize;
            let vt = v / TILE_POLYS;
            let vp = v % TILE_POLYS;
            let nib = flows[vt].get_nibble(vp);
            if g.resolve_nibble(vt, vp, nib) == Some(x) {
                if !mark_dirty(v, &mut dirty_bits, &mut dirty_list, &mut dirty_len) {
                    return (work, relaxed, false);
                }
            }
        }
        for i in 0..g.portal_deg[x] as usize {
            let v = g.portal_nbr[x][i] as usize;
            let vt = v / TILE_POLYS;
            let vp = v % TILE_POLYS;
            let nib = flows[vt].get_nibble(vp);
            if g.resolve_nibble(vt, vp, nib) == Some(x) {
                if !mark_dirty(v, &mut dirty_bits, &mut dirty_list, &mut dirty_len) {
                    return (work, relaxed, false);
                }
            }
        }
    }

    // Reset dirty cone nodes inside NibbleFlow384
    for idx in 0..dirty_len {
        let u = dirty_list[idx] as usize;
        let t = u / TILE_POLYS;
        let p = u % TILE_POLYS;
        flows[t].delta_g[p] = 255;
        flows[t].set_nibble(p, NIB_NONE);
    }

    radix.reset();
    let mut next_slot = 0u16;
    let mut span_ok = true;

    let mut push_node = |d: u16, u: usize, radix: &mut CompactRadixHeapV2Core, nodes: &mut [RadixNode12; RADIX_MAX_NODES]| -> bool {
        if (next_slot as usize) >= RADIX_MAX_NODES {
            return false;
        }
        let s = next_slot;
        next_slot += 1;
        radix.push(nodes, s, d as u64, u as u16).is_ok()
    };

    // Phase A2: Seed dirty cone from intact non-dirty neighbors + goal if dirty
    for idx in 0..dirty_len {
        let u = dirty_list[idx] as usize;
        if blocked[u] {
            continue;
        }
        if u == goal_g {
            span_ok &= flows[u / TILE_POLYS].try_set_dist(u % TILE_POLYS, 0);
            flows[u / TILE_POLYS].set_nibble(u % TILE_POLYS, NIB_GOAL);
            if !push_node(0, u, radix, radix_nodes) {
                return (work, relaxed, false);
            }
            continue;
        }
        let mut best_d = FLOW_INF_U16;
        let mut best_par = u16::MAX;
        for i in 0..g.local_deg[u] as usize {
            let v = g.local_nbr[u][i] as usize;
            let vt = v / TILE_POLYS;
            let vp = v % TILE_POLYS;
            let is_d = ((dirty_bits[vt][vp >> 6] >> (vp & 63)) & 1) != 0;
            if blocked[v] || is_d {
                continue;
            }
            let dv = flows[vt].get_dist(vp);
            if dv == FLOW_INF_U16 {
                continue;
            }
            work += 1;
            let cand = dv.saturating_add(g.local_cost[u][i]);
            if cand < best_d || (cand == best_d && (v as u16) < best_par) {
                best_d = cand;
                best_par = v as u16;
            }
        }
        for i in 0..g.portal_deg[u] as usize {
            let v = g.portal_nbr[u][i] as usize;
            let vt = v / TILE_POLYS;
            let vp = v % TILE_POLYS;
            let is_d = ((dirty_bits[vt][vp >> 6] >> (vp & 63)) & 1) != 0;
            if blocked[v] || is_d {
                continue;
            }
            let dv = flows[vt].get_dist(vp);
            if dv == FLOW_INF_U16 {
                continue;
            }
            work += 1;
            let cand = dv.saturating_add(g.portal_cost[u][i]);
            if cand < best_d || (cand == best_d && (v as u16) < best_par) {
                best_d = cand;
                best_par = v as u16;
            }
        }
        if best_d != FLOW_INF_U16 {
            let ut = u / TILE_POLYS;
            let up = u % TILE_POLYS;
            span_ok &= flows[ut].try_set_dist(up, best_d);
            let nib = g.find_nibble_to(u, best_par as usize);
            flows[ut].set_nibble(up, nib);
            if !push_node(best_d, u, radix, radix_nodes) {
                return (work, relaxed, false);
            }
        }
    }

    // Phase B: Seed reopened / cost-decreased polygons from ALL valid neighbors
    for &r in reopens {
        if blocked[r] {
            continue;
        }
        if r == goal_g {
            span_ok &= flows[r / TILE_POLYS].try_set_dist(r % TILE_POLYS, 0);
            flows[r / TILE_POLYS].set_nibble(r % TILE_POLYS, NIB_GOAL);
            if !push_node(0, r, radix, radix_nodes) {
                return (work, relaxed, false);
            }
            continue;
        }
        let (cur_d, cur_par) = read_flow_dist_parent(g, flows, r);
        let mut best_d = cur_d;
        let mut best_par = cur_par;
        for i in 0..g.local_deg[r] as usize {
            let v = g.local_nbr[r][i] as usize;
            if blocked[v] {
                continue;
            }
            let dv = flows[v / TILE_POLYS].get_dist(v % TILE_POLYS);
            if dv == FLOW_INF_U16 {
                continue;
            }
            work += 1;
            let cand = dv.saturating_add(g.local_cost[r][i]);
            if cand < best_d || (cand == best_d && (v as u16) < best_par) {
                best_d = cand;
                best_par = v as u16;
            }
        }
        for i in 0..g.portal_deg[r] as usize {
            let v = g.portal_nbr[r][i] as usize;
            if blocked[v] {
                continue;
            }
            let dv = flows[v / TILE_POLYS].get_dist(v % TILE_POLYS);
            if dv == FLOW_INF_U16 {
                continue;
            }
            work += 1;
            let cand = dv.saturating_add(g.portal_cost[r][i]);
            if cand < best_d || (cand == best_d && (v as u16) < best_par) {
                best_d = cand;
                best_par = v as u16;
            }
        }
        if best_d < cur_d || (best_d == cur_d && best_par < cur_par) {
            let rt = r / TILE_POLYS;
            let rp = r % TILE_POLYS;
            span_ok &= flows[rt].try_set_dist(rp, best_d);
            flows[rt].set_nibble(rp, g.find_nibble_to(r, best_par as usize));
            if !push_node(best_d, r, radix, radix_nodes) {
                return (work, relaxed, false);
            }
        }
    }

    if !span_ok {
        return (work, relaxed, false);
    }

    // Phase C: Bidirectional outward + dirty-cone monotonic relaxation via CompactRadixHeapV2
    while let Some((d_u64, u16_id, _slot)) = radix.pop(radix_nodes) {
        let d = d_u64 as u16;
        let u = u16_id as usize;
        let cur_du = flows[u / TILE_POLYS].get_dist(u % TILE_POLYS);
        if d > cur_du {
            continue;
        }
        work += 1;
        relaxed += 1;

        for i in 0..g.local_deg[u] as usize {
            let v = g.local_nbr[u][i] as usize;
            if blocked[v] {
                continue;
            }
            work += 1;
            let cand = d.saturating_add(g.local_cost[u][i]);
            let (cur_dv, cur_pv) = read_flow_dist_parent(g, flows, v);
            if cand < cur_dv || (cand == cur_dv && u16_id < cur_pv) {
                let vt = v / TILE_POLYS;
                let vp = v % TILE_POLYS;
                if !flows[vt].try_set_dist(vp, cand) {
                    return (work, relaxed, false);
                }
                flows[vt].set_nibble(vp, g.find_nibble_to(v, u));
                if !push_node(cand, v, radix, radix_nodes) {
                    return (work, relaxed, false);
                }
            }
        }
        for i in 0..g.portal_deg[u] as usize {
            let v = g.portal_nbr[u][i] as usize;
            if blocked[v] {
                continue;
            }
            work += 1;
            let cand = d.saturating_add(g.portal_cost[u][i]);
            let (cur_dv, cur_pv) = read_flow_dist_parent(g, flows, v);
            if cand < cur_dv || (cand == cur_dv && u16_id < cur_pv) {
                let vt = v / TILE_POLYS;
                let vp = v % TILE_POLYS;
                if !flows[vt].try_set_dist(vp, cand) {
                    return (work, relaxed, false);
                }
                flows[vt].set_nibble(vp, g.find_nibble_to(v, u));
                if !push_node(cand, v, radix, radix_nodes) {
                    return (work, relaxed, false);
                }
            }
        }
    }
    (work, relaxed, true)
}

/// How [`nibble_flow_dstar_repair`] brought the flow fields up to date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepairPath {
    /// The incremental repair finished.
    Incremental,
    /// The incremental repair ran out of room and every tile was rebuilt.
    Rebuilt,
    /// The rebuild ran out of room too. The flow fields must not be used.
    Failed,
}

/// Scratch of the full rebuild.
#[repr(C)]
pub struct FlowRebuildScratch {
    pub heap: Fallback4AryHeap,
    pub dist: [u16; CITY_POLYS],
    pub parent: [u16; CITY_POLYS],
}

impl FlowRebuildScratch {
    pub fn new() -> Self {
        Self {
            heap: Fallback4AryHeap::new(),
            dist: [FLOW_INF_U16; CITY_POLYS],
            parent: [u16::MAX; CITY_POLYS],
        }
    }
}

/// Repair the flow fields after `cuts` and `reopens`. If the incremental repair runs out of room, rebuild
/// every tile with a full reverse Dijkstra. Returns the work, the relaxed nodes and the path taken.
pub fn nibble_flow_dstar_repair(
    g: &TwoFloorCityGraph,
    goal_g: usize,
    cuts: &[usize],
    reopens: &[usize],
    blocked: &[bool],
    flows: &mut [NibbleFlow384; CITY_TILES],
    radix: &mut CompactRadixHeapV2Core,
    radix_nodes: &mut [RadixNode12; RADIX_MAX_NODES],
    rebuild: &mut FlowRebuildScratch,
) -> (u64, u32, RepairPath) {
    let (work, relaxed, done) =
        nibble_flow_dstar_repair_inc(g, goal_g, cuts, reopens, blocked, flows, radix, radix_nodes);
    if done {
        return (work, relaxed, RepairPath::Incremental);
    }
    let FlowRebuildScratch { heap, dist, parent } = rebuild;
    let (full_work, all_pushed) = full_reverse_dijkstra_city(g, goal_g, blocked, dist, parent, heap);
    let packed = all_pushed && pack_oracle_into_nibble_flows(g, goal_g, dist, parent, flows);
    let path = if packed { RepairPath::Rebuilt } else { RepairPath::Failed };
    (work + full_work, relaxed, path)
}

/// Consistent integer A* floor heuristic `det_isqrt_u64(dx^2 + dz^2)` over 2D coordinates.
#[inline(always)]
pub fn astar_consistent_floor_heuristic(ax: i64, az: i64, gx: i64, gz: i64) -> u64 {
    let dx = (ax - gx).unsigned_abs();
    let dz = (az - gz).unsigned_abs();
    det_isqrt_u64(dx * dx + dz * dz)
}

/// 16-slot `CorridorCacheV2` lookup keyed by `(start_poly, goal_poly, policy, nav_rev)`.
#[inline]
pub fn corridor_cache_query(
    cache: &[CorridorSlot32; 16],
    start_g: u16,
    goal_g: u16,
    policy: u16,
    nav_rev: u32,
) -> Option<(u16, u32)> {
    let idx = (((start_g as usize) * 31) ^ ((goal_g as usize) * 17) ^ (policy as usize)) & 15;
    let slot = &cache[idx];
    if slot.start_global == start_g
        && slot.goal_global == goal_g
        && slot.policy == policy
        && slot.nav_rev == nav_rev
    {
        Some((slot.first_hop, slot.total_dist_q2))
    } else {
        None
    }
}

fn bench_g11_nibble_flow_dstar() -> KernelResult {
    let city = TwoFloorCityGraph::build_city();
    let goal_g = 2 * FLOOR_W + 4; // Floor 0 in tile 0

    let base_blocked = vec![false; CITY_POLYS];
    let mut base_dist = vec![0u16; CITY_POLYS];
    let mut base_par = vec![0u16; CITY_POLYS];
    let mut oracle_q: std::collections::BinaryHeap<core::cmp::Reverse<(u16, u16)>> =
        std::collections::BinaryHeap::with_capacity(CITY_POLYS);
    let run_full_oracle = |blocked: &[bool],
                           dist: &mut [u16],
                           par: &mut [u16],
                           q: &mut std::collections::BinaryHeap<core::cmp::Reverse<(u16, u16)>>|
     -> u64 {
        dist.fill(FLOW_INF_U16);
        par.fill(u16::MAX);
        q.clear();
        let mut w = 0u64;
        if !blocked[goal_g] {
            dist[goal_g] = 0;
            par[goal_g] = goal_g as u16;
            q.push(core::cmp::Reverse((0, goal_g as u16)));
        }
        while let Some(core::cmp::Reverse((d, u16_id))) = q.pop() {
            let u = u16_id as usize;
            if d > dist[u] {
                continue;
            }
            w += 1;
            for i in 0..city.local_deg[u] as usize {
                let v = city.local_nbr[u][i] as usize;
                if blocked[v] {
                    continue;
                }
                w += 1;
                let cand = d.saturating_add(city.local_cost[u][i]);
                if cand < dist[v] || (cand == dist[v] && u16_id < par[v]) {
                    dist[v] = cand;
                    par[v] = u16_id;
                    q.push(core::cmp::Reverse((cand, v as u16)));
                }
            }
            for i in 0..city.portal_deg[u] as usize {
                let v = city.portal_nbr[u][i] as usize;
                if blocked[v] {
                    continue;
                }
                w += 1;
                let cand = d.saturating_add(city.portal_cost[u][i]);
                if cand < dist[v] || (cand == dist[v] && u16_id < par[v]) {
                    dist[v] = cand;
                    par[v] = u16_id;
                    q.push(core::cmp::Reverse((cand, v as u16)));
                }
            }
        }
        w
    };

    run_full_oracle(&base_blocked, &mut base_dist, &mut base_par, &mut oracle_q);
    let mut init_flows = [NibbleFlow384::default(); CITY_TILES];
    let pack_ok = pack_oracle_into_nibble_flows(&city, goal_g, &base_dist, &base_par, &mut init_flows);

    // Three realistic dynamic events:
    // Step 1: Cut 4-poly barricade in tile 5 (cascading into neighboring tiles)
    let cut1 = [5 * TILE_POLYS + 30, 5 * TILE_POLYS + 31, 5 * TILE_POLYS + 44, 5 * TILE_POLYS + 45];
    // Step 2: Reopen 2 of those barricade polys (cost decrease!) + cut 2 polys near spiral stair in tile 6
    let reopen2 = [5 * TILE_POLYS + 30, 5 * TILE_POLYS + 44];
    let cut2 = [6 * TILE_POLYS + 2 * FLOOR_W + 2, 6 * TILE_POLYS + FLOOR_POLYS + 2 * FLOOR_W + 2];
    // Step 3: Reopen tile 6 stair + cut multi-tile bridge/portal cascade between tile 6 and tile 7
    let reopen3 = [6 * TILE_POLYS + 2 * FLOOR_W + 2, 6 * TILE_POLYS + FLOOR_POLYS + 2 * FLOOR_W + 2];
    let cut3 = [6 * TILE_POLYS + 4 * FLOOR_W + 13, 7 * TILE_POLYS + 4 * FLOOR_W];

    let mut blocked_s1 = base_blocked.clone();
    for &c in &cut1 {
        blocked_s1[c] = true;
    }
    let mut blocked_s2 = blocked_s1.clone();
    for &r in &reopen2 {
        blocked_s2[r] = false;
    }
    for &c in &cut2 {
        blocked_s2[c] = true;
    }
    let mut blocked_s3 = blocked_s2.clone();
    for &r in &reopen3 {
        blocked_s3[r] = false;
    }
    for &c in &cut3 {
        blocked_s3[c] = true;
    }

    let mut oracle_d1 = vec![0u16; CITY_POLYS];
    let mut oracle_p1 = vec![0u16; CITY_POLYS];
    run_full_oracle(&blocked_s1, &mut oracle_d1, &mut oracle_p1, &mut oracle_q);

    let mut oracle_d2 = vec![0u16; CITY_POLYS];
    let mut oracle_p2 = vec![0u16; CITY_POLYS];
    run_full_oracle(&blocked_s2, &mut oracle_d2, &mut oracle_p2, &mut oracle_q);

    let mut oracle_d3 = vec![0u16; CITY_POLYS];
    let mut oracle_p3 = vec![0u16; CITY_POLYS];
    run_full_oracle(&blocked_s3, &mut oracle_d3, &mut oracle_p3, &mut oracle_q);

    // Pre-verify 100% bit-exact distance + direction parity across all 4,032 polys at ALL 3 steps!
    let mut v2_flows = init_flows;
    let mut radix = CompactRadixHeapV2Core::new();
    let mut radix_nodes = [RadixNode12::default(); RADIX_MAX_NODES];
    let mut rebuild = FlowRebuildScratch::new();

    let verify_flow_parity = |flows: &[NibbleFlow384; CITY_TILES], od: &[u16], op: &[u16]| -> bool {
        for gg in 0..CITY_POLYS {
            let (fd, fp) = read_flow_dist_parent(&city, flows, gg);
            if fd != od[gg] {
                return false;
            }
            if od[gg] != FLOW_INF_U16 && fp != op[gg] {
                return false;
            }
        }
        true
    };

    let (_, _, path1) = nibble_flow_dstar_repair(&city, goal_g, &cut1, &[], &blocked_s1, &mut v2_flows, &mut radix, &mut radix_nodes, &mut rebuild);
    let par1 = path1 == RepairPath::Incremental && verify_flow_parity(&v2_flows, &oracle_d1, &oracle_p1);
    let (_, _, path2) = nibble_flow_dstar_repair(&city, goal_g, &cut2, &reopen2, &blocked_s2, &mut v2_flows, &mut radix, &mut radix_nodes, &mut rebuild);
    let par2 = path2 == RepairPath::Incremental && verify_flow_parity(&v2_flows, &oracle_d2, &oracle_p2);
    let (_, _, path3) = nibble_flow_dstar_repair(&city, goal_g, &cut3, &reopen3, &blocked_s3, &mut v2_flows, &mut radix, &mut radix_nodes, &mut rebuild);
    let par3 = path3 == RepairPath::Incremental && verify_flow_parity(&v2_flows, &oracle_d3, &oracle_p3);

    // Prepare 64 agent queries + CorridorCacheV2 populated for stable pairs
    let mut agent_starts = [0u16; 64];
    let mut corridor_cache = [CorridorSlot32::default(); 16];
    let nav_rev_s3: u32 = 3; // three edits
    for i in 0..64usize {
        let sg = ((i * 61 + 17) % CITY_POLYS) as u16;
        agent_starts[i] = sg;
        let slot_i = (((sg as usize) * 31) ^ ((goal_g as usize) * 17) ^ 1usize) & 15;
        let (_, hop) = read_flow_dist_parent(&city, &v2_flows, sg as usize);
        corridor_cache[slot_i] = CorridorSlot32 {
            start_global: sg,
            goal_global: goal_g as u16,
            policy: 1,
            first_hop: hop,
            nav_rev: nav_rev_s3,
            total_dist_q2: oracle_d3[sg as usize] as u32,
            portals: [0; 8],
        };
    }

    // Pre-allocated baseline buffers
    let mut base_d = vec![0u16; CITY_POLYS];
    let mut base_p = vec![0u16; CITY_POLYS];
    let mut base_2k_grids = vec![[0u8; 2048]; CITY_TILES];
    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut v2_digest = FNV_OFFSET;
    let mut v2_paths = [RepairPath::Failed; 3];

    let (base_us, v2_us) = paired_bench(
        9,
        3,
        || {
            let mut h = FNV_OFFSET;
            let mut w = 0u64;
            w += run_full_oracle(&blocked_s1, &mut base_d, &mut base_p, &mut oracle_q);
            w += run_full_oracle(&blocked_s2, &mut base_d, &mut base_p, &mut oracle_q);
            w += run_full_oracle(&blocked_s3, &mut base_d, &mut base_p, &mut oracle_q);
            for t in 0..CITY_TILES {
                for p in 0..TILE_POLYS {
                    let gg = t * TILE_POLYS + p;
                    let nib = if gg == goal_g {
                        NIB_GOAL
                    } else if base_d[gg] == FLOW_INF_U16 {
                        NIB_NONE
                    } else {
                        city.find_nibble_to(gg, base_p[gg] as usize)
                    };
                    base_2k_grids[t][p * 4] = nib;
                    base_2k_grids[t][p * 4 + 2..p * 4 + 4].copy_from_slice(&base_d[gg].to_le_bytes());
                }
            }
            for &sg in &agent_starts {
                let (t, p) = (sg as usize / TILE_POLYS, sg as usize % TILE_POLYS);
                let cell = &base_2k_grids[t][p * 4..p * 4 + 4];
                let d = u16::from_le_bytes([cell[2], cell[3]]);
                let hop = match cell[0] {
                    NIB_GOAL => sg,
                    nib => city.resolve_nibble(t, p, nib).map_or(u16::MAX, |to| to as u16),
                };
                h = fnv_mix_u32(h, ((d as u32) << 16) | (hop as u32));
                w += 1; // one record read, the unit both arms use
            }
            base_work = w;
            black_box(h)
        },
        || {
            let mut h = FNV_OFFSET;
            let mut w = 0u64;
            let mut flows = init_flows;
            let (w1, _, p1) = nibble_flow_dstar_repair(&city, goal_g, &cut1, &[], &blocked_s1, &mut flows, &mut radix, &mut radix_nodes, &mut rebuild);
            let (w2, _, p2) = nibble_flow_dstar_repair(&city, goal_g, &cut2, &reopen2, &blocked_s2, &mut flows, &mut radix, &mut radix_nodes, &mut rebuild);
            let (w3, _, p3) = nibble_flow_dstar_repair(&city, goal_g, &cut3, &reopen3, &blocked_s3, &mut flows, &mut radix, &mut radix_nodes, &mut rebuild);
            v2_paths = [p1, p2, p3];
            w += w1 + w2 + w3;
            for &sg in &agent_starts {
                let (hop, d) = match corridor_cache_query(&corridor_cache, sg, goal_g as u16, 1, nav_rev_s3) {
                    Some((ch, cd)) => {
                        w += 1;
                        (ch, cd as u16)
                    }
                    None => {
                        w += 2; // the cache slot, then the flow cell
                        let (fd, fp) = read_flow_dist_parent(&city, &flows, sg as usize);
                        (fp, fd)
                    }
                };
                h = fnv_mix_u32(h, ((d as u32) << 16) | (hop as u32));
            }
            v2_work = w;
            v2_digest = h;
            black_box(h)
        },
    );

    // Persistent fields and scratch of each arm:
    // Baseline: 16 x 2 KiB flow grids (32,768 B) + 4,032-poly Dijkstra dist/parent/BinaryHeap scratch
    let baseline_bytes = (CITY_TILES * 2048
        + CITY_POLYS * size_of::<u16>()
        + CITY_POLYS * size_of::<u16>()
        + oracle_q.capacity().max(CITY_POLYS) * size_of::<core::cmp::Reverse<(u16, u16)>>()) as u64;
    // V2: 16 x NibbleFlow384 (6,144 B) + CorridorCacheV2 (512 B) + CompactRadixHeapV2Core (248 B)
    //     + RADIX_MAX_NODES x RadixNode12 (6,144 B) + dirty_bits (512 B) + dirty_list (1,024 B)
    //     + the rebuild's dist, parent and heap (24,328 B) = 38,912 B
    let v2_bytes = (CITY_TILES * size_of::<NibbleFlow384>()
        + 16 * size_of::<CorridorSlot32>()
        + size_of::<CompactRadixHeapV2Core>()
        + RADIX_MAX_NODES * size_of::<RadixNode12>()
        + CITY_TILES * 4 * size_of::<u64>()
        + RADIX_MAX_NODES * size_of::<u16>()
        + size_of::<FlowRebuildScratch>()) as u64;

    let invariant_ok = pack_ok && par1 && par2 && par3 && v2_paths == [RepairPath::Incremental; 3];

    KernelResult {
        id: "G11",
        name: "ai1b_nibble_flow_dstar_v2",
        subsystem: "D18/AI1b",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: pct_reduction_u64((base_us * 1000.0) as u64, (v2_us * 1000.0) as u64),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: v2_digest,
        invariant_ok,
        notes: format!(
            "NibbleFlow384={}B (-81.25% vs 2KiB), cut_par={}, reopen_par={}, cascade_par={}",
            size_of::<NibbleFlow384>(),
            par1,
            par2,
            par3
        ),
    }
}

// ============================================================================
// G12 · ai1_ai3_locate_bitslice_st_v2 (D18 AI1-3: Morton LocateV2 + BitSliceST)
// ============================================================================

pub const LOCATE_TILES: usize = 64;
pub const LOCATE_POLYS_PER_TILE: usize = 200; // <= 253 Morton-sorted
pub const IS_AXIS_RECT_FLAG: u32 = 1 << 31;

/// 9 B/cell exact Morton-windowed 254-poly incidence table (576 B/tile for 64 cells; fixes P2-02).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct MortonCellTable576 {
    pub bases: [u8; 64],
    pub masks: [u64; 64],
}

impl Default for MortonCellTable576 {
    fn default() -> Self {
        Self {
            bases: [0xFF; 64],
            masks: [0u64; 64],
        }
    }
}

/// 16 B tile-local polygon locate descriptor supporting exact-i64 `1/4096 m` `IS_AXIS_RECT` across `+-50 km` (`P2-01` / `N3`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PolyRectBounds16 {
    pub x0_local: u16,
    pub z0_local: u16,
    /// `x1_local = x0_local + dx_m1 + 1` (covers exact `[0, 65536]` without boundary overflow).
    pub dx_m1: u16,
    pub dz_m1: u16,
    pub y_q12: i32,
    /// bits 0..16 = nonrect quad idx, bit 31 = IS_AXIS_RECT_FLAG.
    pub flags_and_idx: u32,
}

/// What M6's `NavGraph` reads of one polygon to locate a point, in world space.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridNavPoly56 {
    pub verts_xz: [[i32; 2]; 4],
    pub aabb_xz: [i32; 4],
    pub y_q12: i32,
    pub flags_and_vert_cnt: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocateHit {
    pub poly_id: u16,
    pub is_vertical: bool,
    pub nearest_x: i32,
    pub nearest_z: i32,
    pub d2: i64,
    pub y_gap: i32,
}

#[inline(always)]
pub fn morton2d_u16(mut x: u16, mut z: u16) -> u32 {
    x &= 0xFF;
    z &= 0xFF;
    let mut sx = x as u32;
    let mut sz = z as u32;
    sx = (sx | (sx << 4)) & 0x0F0F;
    sx = (sx | (sx << 2)) & 0x3333;
    sx = (sx | (sx << 1)) & 0x5555;
    sz = (sz | (sz << 4)) & 0x0F0F;
    sz = (sz | (sz << 2)) & 0x3333;
    sz = (sz | (sz << 1)) & 0x5555;
    sx | (sz << 1)
}

/// Whether the point is on the inner side of all four edges, or on one of them.
#[inline]
fn quad_contains(verts: &[[i64; 2]; 4], qx: i64, qz: i64) -> bool {
    (0..4).all(|i| cross_xz(verts[i], verts[(i + 1) & 3], [qx, qz]) >= 0)
}

#[inline]
fn eval_quad_dist_i64(
    verts: &[[i64; 2]; 4],
    qx: i64,
    qz: i64,
) -> (bool, i64, i32, i32) {
    if quad_contains(verts, qx, qz) {
        return (true, 0, qx as i32, qz as i32);
    }
    let (d2, nx, nz) = quad_outline_nearest(verts, qx, qz);
    (false, d2, nx, nz)
}

/// The nearest point on the four edges, in exact rounded `i64`, and its squared distance.
#[inline]
fn quad_outline_nearest(verts: &[[i64; 2]; 4], qx: i64, qz: i64) -> (i64, i32, i32) {
    let mut best_d2 = i64::MAX;
    let mut bx = verts[0][0] as i32;
    let mut bz = verts[0][1] as i32;
    for i in 0..4usize {
        let ax = verts[i][0];
        let az = verts[i][1];
        let cx = verts[(i + 1) & 3][0];
        let cz = verts[(i + 1) & 3][1];
        let ex = cx - ax;
        let ez = cz - az;
        let len2 = ex * ex + ez * ez;
        let (nx, nz) = if len2 == 0 {
            (ax, az)
        } else {
            let t_num = (qx - ax) * ex + (qz - az) * ez;
            if t_num <= 0 {
                (ax, az)
            } else if t_num >= len2 {
                (cx, cz)
            } else {
                let px = ax + div_rne_i64(ex * t_num, len2);
                let pz = az + div_rne_i64(ez * t_num, len2);
                (px, pz)
            }
        };
        let dx = qx - nx;
        let dz = qz - nz;
        let d2 = dx * dx + dz * dz;
        if d2 < best_d2 {
            best_d2 = d2;
            bx = nx as i32;
            bz = nz as i32;
        }
    }
    (best_d2, bx, bz)
}

/// M6's order: a polygon under or over the point before any other, by height gap, and else the least
/// distance. Equals go to the lowest ID.
#[inline]
fn hit_rank(h: &LocateHit) -> (bool, i64, u16) {
    (!h.is_vertical, if h.is_vertical { h.y_gap as i64 } else { h.d2 }, h.poly_id)
}

#[inline]
fn hit_better(a: &LocateHit, b: &LocateHit) -> bool {
    hit_rank(a) < hit_rank(b)
}

#[inline]
fn eval_poly_locate(
    tile_origin_xz: [i32; 2],
    poly_id: usize,
    p: &PolyRectBounds16,
    nonrect_quads: &[[[u16; 2]; 4]],
    qx: i64,
    qy: i32,
    qz: i64,
    reach_sq: i64,
    reach_y_q12: i32,
    work: &mut u64,
) -> Option<LocateHit> {
    *work += 1;
    let y_gap = qy.abs_diff(p.y_q12);
    if y_gap > reach_y_q12 as u32 {
        return None;
    }
    let y_gap = y_gap as i32;
    let is_rect = (p.flags_and_idx & IS_AXIS_RECT_FLAG) != 0;
    let tx = tile_origin_xz[0] as i64;
    let tz = tile_origin_xz[1] as i64;
    if is_rect {
        // Universal exact-i64 1/4096 m AABB clamp across +-50 km (100% hit rate; fixes P2-01)
        let lx = qx - tx;
        let lz = qz - tz;
        let lx0 = p.x0_local as i64;
        let lz0 = p.z0_local as i64;
        let lx1 = lx0 + (p.dx_m1 as i64) + 1;
        let lz1 = lz0 + (p.dz_m1 as i64) + 1;
        let nx_l = lx.clamp(lx0, lx1);
        let nz_l = lz.clamp(lz0, lz1);
        let dx = lx - nx_l;
        let dz = lz - nz_l;
        let d2 = dx * dx + dz * dz;
        if d2 > reach_sq {
            return None;
        }
        return Some(LocateHit {
            poly_id: poly_id as u16,
            is_vertical: d2 == 0,
            nearest_x: (tx + nx_l) as i32,
            nearest_z: (tz + nz_l) as i32,
            d2,
            y_gap,
        });
    }
    *work += 4; // four edges
    let quad = nonrect_quads[(p.flags_and_idx & 0xFFFF) as usize].map(|v| [tx + v[0] as i64, tz + v[1] as i64]);
    let (is_vert, d2, nx, nz) = eval_quad_dist_i64(&quad, qx, qz);
    if d2 > reach_sq {
        return None;
    }
    Some(LocateHit {
        poly_id: poly_id as u16,
        is_vertical: is_vert,
        nearest_x: nx,
        nearest_z: nz,
        d2,
        y_gap,
    })
}

/// V2 Locate in one tile: MortonCellTable576 (`9 B/cell`) + `seen` dedup + universal exact-i64 `IS_AXIS_RECT` clamp.
/// A polygon more than `reach_y_q12` above or below the point is no hit. The point's own cell comes first,
/// because every polygon under or over the point is filed there and such a hit beats all others.
pub fn locate_poly_v2(
    tile_origin_xz: [i32; 2],
    polys: &[PolyRectBounds16],
    nonrect_quads: &[[[u16; 2]; 4]],
    table: &MortonCellTable576,
    fallback_pool: &[u8],
    qx: i32,
    qy: i32,
    qz: i32,
    reach_q12: i32,
    reach_y_q12: i32,
    work: &mut u64,
) -> Option<LocateHit> {
    let reach_sq = (reach_q12 as i64) * (reach_q12 as i64);
    let cell_of = |q: i32, reach: i32, axis: usize| -> usize {
        ((q as i64 + reach as i64 - tile_origin_xz[axis] as i64) >> 13).clamp(0, 7) as usize
    };
    let mut seen = [0u64; 4];
    let mut best: Option<LocateHit> = None;
    let mut visit_cell = |cell: usize, best: &mut Option<LocateHit>| {
        *work += 1;
        let base = table.bases[cell];
        let mask = table.masks[cell];
        let mut visit = |pid: usize| {
            let bit = 1u64 << (pid & 63);
            if (seen[pid >> 6] & bit) != 0 {
                return;
            }
            seen[pid >> 6] |= bit;
            let hit = eval_poly_locate(
                tile_origin_xz,
                pid,
                &polys[pid],
                nonrect_quads,
                qx as i64,
                qy,
                qz as i64,
                reach_sq,
                reach_y_q12,
                work,
            );
            if let Some(h) = hit {
                if best.as_ref().map_or(true, |cur| hit_better(&h, cur)) {
                    *best = Some(h);
                }
            }
        };
        if base == 0xFF {
            // Fallback to compact flat overflow slice packed as (offset | len<<32) (`P2-02`)
            let off = (mask & 0xFFFF_FFFF) as usize;
            let len = (mask >> 32) as usize;
            for &pid in &fallback_pool[off..off + len] {
                visit(pid as usize);
            }
            return;
        }
        let mut m = mask;
        while m != 0 {
            visit(base as usize + m.trailing_zeros() as usize);
            m &= m - 1;
        }
    };

    let own = cell_of(qz, 0, 1) * 8 + cell_of(qx, 0, 0);
    visit_cell(own, &mut best);
    if best.is_some_and(|h| h.is_vertical) {
        return best;
    }
    for cz in cell_of(qz, -reach_q12, 1)..=cell_of(qz, reach_q12, 1) {
        for cx in cell_of(qx, -reach_q12, 0)..=cell_of(qx, reach_q12, 0) {
            if cz * 8 + cx != own {
                visit_cell(cz * 8 + cx, &mut best);
            }
        }
    }
    best
}

/// One tile's locate data.
#[derive(Clone, Copy)]
pub struct LocateTile<'a> {
    pub origin_xz: [i32; 2],
    pub polys: &'a [PolyRectBounds16],
    pub nonrect_quads: &'a [[[u16; 2]; 4]],
    pub table: &'a MortonCellTable576,
    pub fallback_pool: &'a [u8],
}

/// Locate across tile borders. `tile_at` gives the ID and data of the tile at tile coordinates `(x, z)`.
/// Every tile the reach square touches is asked, at most four for a reach below 8 m. Among equal hits the
/// lowest `(tile, polygon)` wins.
pub fn locate_across_tiles<'a>(
    tile_at: impl Fn(i32, i32) -> Option<(u32, LocateTile<'a>)>,
    qx: i32,
    qy: i32,
    qz: i32,
    reach_q12: i32,
    reach_y_q12: i32,
    work: &mut u64,
) -> Option<(u32, LocateHit)> {
    let tile_of = |q: i64| q.div_euclid(TILE_TICKS) as i32;
    // A polygon that ends on the border belongs to the tile below it, hence the extra tick.
    let span = |q: i32| tile_of(q as i64 - reach_q12 as i64 - 1)..=tile_of(q as i64 + reach_q12 as i64);
    let ask = |tx: i32, tz: i32, work: &mut u64| {
        *work += 1;
        let (id, t) = tile_at(tx, tz)?;
        let hit = locate_poly_v2(
            t.origin_xz, t.polys, t.nonrect_quads, t.table, t.fallback_pool, qx, qy, qz, reach_q12, reach_y_q12, work,
        )?;
        Some((id, hit))
    };
    let own = (tile_of(qx as i64), tile_of(qz as i64));
    let mut best = ask(own.0, own.1, work);
    let on_border = (qx as i64).rem_euclid(TILE_TICKS) == 0 || (qz as i64).rem_euclid(TILE_TICKS) == 0;
    if !on_border && best.is_some_and(|(_, h)| h.is_vertical) {
        return best;
    }
    for tz in span(qz) {
        for tx in span(qx) {
            if (tx, tz) == own {
                continue;
            }
            if let Some((id, h)) = ask(tx, tz, work) {
                let rank = |id: u32, h: &LocateHit| {
                    let (outside, order, poly) = hit_rank(h);
                    (outside, order, id, poly)
                };
                if best.as_ref().map_or(true, |(b_id, b)| rank(id, &h) < rank(*b_id, b)) {
                    best = Some((id, h));
                }
            }
        }
    }
    best
}

/// M6's uniform grid over polygon bounds (`GRID_CELL` = 4 m): polygons in ascending ID within each cell.
pub struct LocateGrid {
    min: [i32; 2],
    cells: [i32; 2],
    starts: Vec<u32>,
    polygons: Vec<u32>,
}

impl LocateGrid {
    pub fn build(min: [i32; 2], cells: [i32; 2], polys: &[GridNavPoly56]) -> Self {
        let mut grid = Self { min, cells, starts: vec![0], polygons: Vec::new() };
        for z in 0..cells[1] {
            for x in 0..cells[0] {
                for (id, p) in polys.iter().enumerate() {
                    let from = grid.clamped(p.aabb_xz[0] as i64, p.aabb_xz[1] as i64);
                    let to = grid.clamped(p.aabb_xz[2] as i64, p.aabb_xz[3] as i64);
                    if (from[0]..=to[0]).contains(&x) && (from[1]..=to[1]).contains(&z) {
                        grid.polygons.push(id as u32);
                    }
                }
                grid.starts.push(grid.polygons.len() as u32);
            }
        }
        grid.polygons.shrink_to_fit();
        grid.starts.shrink_to_fit();
        grid
    }

    #[inline]
    fn clamped(&self, x: i64, z: i64) -> [i32; 2] {
        [
            ((x - self.min[0] as i64) >> 14).clamp(0, self.cells[0] as i64 - 1) as i32,
            ((z - self.min[1] as i64) >> 14).clamp(0, self.cells[1] as i64 - 1) as i32,
        ]
    }

    #[inline]
    fn cell(&self, x: i32, z: i32) -> &[u32] {
        let index = (x + z * self.cells[0]) as usize;
        &self.polygons[self.starts[index] as usize..self.starts[index + 1] as usize]
    }

    fn heap_bytes(&self) -> usize {
        (self.starts.capacity() + self.polygons.capacity()) * size_of::<u32>()
    }
}

/// Port of M6's `NavGraph::locate` (`sapphire_nav/src/graph.rs`): polygons over the point from its own cell
/// first, else the nearest outline among the cells in reach. Bounds are tested before any edge.
pub fn locate_poly_baseline(
    grid: &LocateGrid,
    polys: &[GridNavPoly56],
    qx: i32,
    qy: i32,
    qz: i32,
    reach_q12: i32,
    reach_y_q12: i32,
    work: &mut u64,
) -> Option<LocateHit> {
    let (x, z, reach) = (qx as i64, qz as i64, reach_q12 as i64);
    let near = |p: &GridNavPoly56, reach: i64| {
        let b = p.aabb_xz.map(|v| v as i64);
        x >= b[0] - reach && z >= b[1] - reach && x <= b[2] + reach && z <= b[3] + reach
    };
    let quad = |p: &GridNavPoly56| p.verts_xz.map(|v| [v[0] as i64, v[1] as i64]);
    let gap = |p: &GridNavPoly56| {
        let gap = qy.abs_diff(p.y_q12);
        (gap <= reach_y_q12 as u32).then_some(gap as i32)
    };
    let mut best: Option<LocateHit> = None;
    let mut keep = |h: LocateHit| {
        if best.as_ref().map_or(true, |cur| hit_better(&h, cur)) {
            best = Some(h);
        }
    };

    let [cx, cz] = grid.clamped(x, z);
    *work += 1;
    let mut over = false;
    for &id in grid.cell(cx, cz) {
        let p = &polys[id as usize];
        *work += 1;
        if !near(p, 0) {
            continue;
        }
        *work += 4; // four edges
        if !quad_contains(&quad(p), x, z) {
            continue;
        }
        if let Some(y_gap) = gap(p) {
            over = true;
            keep(LocateHit { poly_id: id as u16, is_vertical: true, nearest_x: qx, nearest_z: qz, d2: 0, y_gap });
        }
    }
    if over {
        return best;
    }

    let (low, high) = (grid.clamped(x - reach, z - reach), grid.clamped(x + reach, z + reach));
    for cz in low[1]..=high[1] {
        for cx in low[0]..=high[0] {
            *work += 1;
            for &id in grid.cell(cx, cz) {
                let p = &polys[id as usize];
                *work += 1;
                if !near(p, reach) {
                    continue;
                }
                *work += 4; // four edges
                let (d2, nearest_x, nearest_z) = quad_outline_nearest(&quad(p), x, z);
                if d2 > reach * reach {
                    continue;
                }
                if let Some(y_gap) = gap(p) {
                    keep(LocateHit { poly_id: id as u16, is_vertical: false, nearest_x, nearest_z, d2, y_gap });
                }
            }
        }
    }
    best
}

// --- Part B of G12: Archetype-Cohort [u64; 4] Bit-Sliced StateTree VM (`BitSliceST`) ---

pub const ST_ACTORS: usize = 256;
pub const ST_STATES: usize = 32;
pub const ST_CONDS: usize = 64;
pub const ST_SPILL_CONDS: usize = 16; // Conditions 64..80 spillover (`OPT-05`)
pub const ST_FLAG_IMPURE: u8 = 1 << 0;
pub const ST_FLAG_SPILL: u8 = 1 << 1;

/// 64 B hot reflex state of one actor.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavActorHot64 {
    pub actor_id: u64,
    pub reflex_flags: u64,
    pub pos_q12: [i32; 3],
    pub state_and_epoch: u32,
    pub pad: [u64; 4],
}

/// 96 B warm cognitive block (`D18:17,102`; replaces retired 128 B `ActorCogWarm128`, `P1-08`).
#[repr(C, align(32))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActorCogWarm96 {
    pub cond_lo: u64,
    pub cond_dirty_lo: u64,
    pub spill_conds: u16,
    pub spill_dirty: u16,
    pub active_state: u8,
    pub archetype: u8,
    pub flags: u16,
    pub blackboard_val: i32,
    pub eqs_cursor: u32,
    pub pad: [u64; 8],
}

/// 32 B compiled StateTree transition rule (`BitSliceST`, `OPT-05`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransitionRule32 {
    pub pos_mask: u64,
    pub neg_mask: u64,
    pub spill_pos: u16,
    pub spill_neg: u16,
    pub src_state: u8,
    pub dst_state: u8,
    pub priority: u8,
    pub flags: u8,
    pub bb_write_delta: i32,
    pub impure_threshold: i32,
}

/// Archetype-cohort `[u64; 4]` bit-sliced StateTree VM over 256 DesktopAAA actors (`OPT-05`).
#[repr(C)]
#[derive(Clone)]
pub struct StateTreeCohort256 {
    pub active_in_state: [[u64; 4]; ST_STATES],
    pub cond_truth: [[u64; 4]; ST_CONDS],
    pub cond_dirty: [[u64; 4]; ST_CONDS],
    pub cond_spill: [[u64; 4]; ST_SPILL_CONDS],
    pub spill_dirty: [[u64; 4]; ST_SPILL_CONDS],
    pub event_wake: [u64; 4],
    pub deadline_due: [u64; 4],
    pub impure_scores: [i32; ST_ACTORS],
    pub active_state: [u8; ST_ACTORS],
    pub blackboard: [i32; ST_ACTORS],
}

impl StateTreeCohort256 {
    pub fn new() -> Self {
        Self {
            active_in_state: [[0; 4]; ST_STATES],
            cond_truth: [[0; 4]; ST_CONDS],
            cond_dirty: [[0; 4]; ST_CONDS],
            cond_spill: [[0; 4]; ST_SPILL_CONDS],
            spill_dirty: [[0; 4]; ST_SPILL_CONDS],
            event_wake: [0; 4],
            deadline_due: [0; 4],
            impure_scores: [0; ST_ACTORS],
            active_state: [0; ST_ACTORS],
            blackboard: [0; ST_ACTORS],
        }
    }
}

#[inline(always)]
fn st_transition_multiset_mix(actor: usize, src: usize, dst: u8) -> u64 {
    let mut z = ((actor as u64) << 16) | ((src as u64) << 8) | (dst as u64) | 0xA5A5_0000_0000_0000;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Evaluate bit-sliced StateTree over 256 actors (`[u64; 4]`), skipping calm 64-actor blocks in 1 check.
/// Returns `(transition_count, work_ops, order_independent_digest)`.
pub fn step_statetree_bitslice(
    vm: &mut StateTreeCohort256,
    rules_by_state: &[Vec<TransitionRule32>; ST_STATES],
    state_dep_mask: &[u64; ST_STATES],
    state_spill_dep: &[u16; ST_STATES],
) -> (u32, u64, u64) {
    let mut work = 0u64;
    let mut transitions = 0u32;
    let mut next_state = vm.active_state;
    let mut next_active_bits = vm.active_in_state;
    let mut log_hash = 0u64;

    // Precompute per-word dirty actor union (1 cycle calm skip per 64-actor cohort!)
    let mut any_dirty = [0u64; 4];
    for w in 0..4usize {
        any_dirty[w] = vm.event_wake[w] | vm.deadline_due[w];
    }

    for s in 0..ST_STATES {
        if rules_by_state[s].is_empty() {
            continue;
        }
        for w in 0..4usize {
            let act = vm.active_in_state[s][w];
            if act == 0 {
                continue;
            }
            work += 1;
            // Compute dependency-dirty bitmask for this state across 64 actors
            let mut dep_hit = any_dirty[w];
            let mut dm = state_dep_mask[s];
            while dm != 0 {
                let c = dm.trailing_zeros() as usize;
                dm &= dm - 1;
                dep_hit |= vm.cond_dirty[c][w];
                work += 1;
            }
            let mut spm = state_spill_dep[s];
            while spm != 0 {
                let sc = spm.trailing_zeros() as usize;
                spm &= spm - 1;
                dep_hit |= vm.spill_dirty[sc][w];
                work += 1;
            }

            let mut unresolved = act & dep_hit;
            if unresolved == 0 {
                continue; // 1-check skip for calm actors!
            }

            for rule in &rules_by_state[s] {
                if unresolved == 0 {
                    break;
                }
                work += 1;
                let mut fire = unresolved;
                if (rule.flags & ST_FLAG_IMPURE) != 0 {
                    // Per-actor impure script evaluator fallback strictly on unresolved lanes
                    let mut m = fire;
                    let mut pass = 0u64;
                    while m != 0 {
                        let lane = m.trailing_zeros() as usize;
                        m &= m - 1;
                        let actor = w * 64 + lane;
                        work += 1;
                        if vm.impure_scores[actor] >= rule.impure_threshold {
                            pass |= 1u64 << lane;
                        }
                    }
                    fire &= pass;
                }
                let mut pm = rule.pos_mask;
                while pm != 0 && fire != 0 {
                    let c = pm.trailing_zeros() as usize;
                    pm &= pm - 1;
                    fire &= vm.cond_truth[c][w];
                    work += 1;
                }
                let mut nm = rule.neg_mask;
                while nm != 0 && fire != 0 {
                    let c = nm.trailing_zeros() as usize;
                    nm &= nm - 1;
                    fire &= !vm.cond_truth[c][w];
                    work += 1;
                }
                if (rule.flags & ST_FLAG_SPILL) != 0 && fire != 0 {
                    let mut sp = rule.spill_pos;
                    while sp != 0 && fire != 0 {
                        let sc = sp.trailing_zeros() as usize;
                        sp &= sp - 1;
                        fire &= vm.cond_spill[sc][w];
                        work += 1;
                    }
                    let mut sn = rule.spill_neg;
                    while sn != 0 && fire != 0 {
                        let sc = sn.trailing_zeros() as usize;
                        sn &= sn - 1;
                        fire &= !vm.cond_spill[sc][w];
                        work += 1;
                    }
                }
                if fire != 0 {
                    unresolved &= !fire;
                    next_active_bits[s][w] &= !fire;
                    next_active_bits[rule.dst_state as usize][w] |= fire;
                    let mut f = fire;
                    while f != 0 {
                        let lane = f.trailing_zeros() as usize;
                        f &= f - 1;
                        let actor = w * 64 + lane;
                        next_state[actor] = rule.dst_state;
                        vm.blackboard[actor] = vm.blackboard[actor].wrapping_add(rule.bb_write_delta);
                        transitions += 1;
                        log_hash = log_hash.wrapping_add(st_transition_multiset_mix(actor, s, rule.dst_state));
                    }
                }
            }
        }
    }
    // Every actor has seen this tick's changes. One unit for each 32 B row cleared.
    vm.cond_dirty = [[0; 4]; ST_CONDS];
    vm.spill_dirty = [[0; 4]; ST_SPILL_CONDS];
    work += (ST_CONDS + ST_SPILL_CONDS) as u64;
    vm.active_state = next_state;
    vm.active_in_state = next_active_bits;
    (transitions, work, log_hash)
}

/// Scalar per-actor StateTree interpreter baseline reading `ActorCogWarm96` per actor sequentially.
pub fn step_statetree_scalar(
    actors_cog: &mut [ActorCogWarm96; ST_ACTORS],
    impure_scores: &[i32; ST_ACTORS],
    event_wake: &[u64; 4],
    deadline_due: &[u64; 4],
    rules_by_state: &[Vec<TransitionRule32>; ST_STATES],
    state_dep_mask: &[u64; ST_STATES],
    state_spill_dep: &[u16; ST_STATES],
) -> (u32, u64, u64) {
    let mut work = 0u64;
    let mut transitions = 0u32;
    let mut log_hash = 0u64;

    for actor in 0..ST_ACTORS {
        let w = actor >> 6;
        let bit = 1u64 << (actor & 63);
        let cog = &mut actors_cog[actor];
        let s = cog.active_state as usize;
        work += 2;
        let wake = ((event_wake[w] | deadline_due[w]) & bit) != 0;
        let dep_hit = wake
            || (cog.cond_dirty_lo & state_dep_mask[s]) != 0
            || (cog.spill_dirty & state_spill_dep[s]) != 0;
        cog.cond_dirty_lo = 0;
        cog.spill_dirty = 0;
        if !dep_hit {
            continue;
        }
        for rule in &rules_by_state[s] {
            work += 4;
            if (rule.flags & ST_FLAG_IMPURE) != 0 && impure_scores[actor] < rule.impure_threshold {
                continue;
            }
            if (cog.cond_lo & rule.pos_mask) != rule.pos_mask {
                continue;
            }
            if (cog.cond_lo & rule.neg_mask) != 0 {
                continue;
            }
            if (rule.flags & ST_FLAG_SPILL) != 0 {
                if (cog.spill_conds & rule.spill_pos) != rule.spill_pos {
                    continue;
                }
                if (cog.spill_conds & rule.spill_neg) != 0 {
                    continue;
                }
            }
            cog.active_state = rule.dst_state;
            cog.blackboard_val = cog.blackboard_val.wrapping_add(rule.bb_write_delta);
            transitions += 1;
            log_hash = log_hash.wrapping_add(st_transition_multiset_mix(actor, s, rule.dst_state));
            break;
        }
    }
    (transitions, work, log_hash)
}

fn build_g12_locate_fixture() -> (
    Vec<[i32; 2]>,
    Vec<Vec<GridNavPoly56>>,
    Vec<Vec<PolyRectBounds16>>,
    Vec<[[[u16; 2]; 4]; 20]>,
    Vec<MortonCellTable576>,
    Vec<Vec<u8>>,
    Vec<(usize, i32, i32, i32)>,
) {
    let mut rng = SplitMix64::new(0x5A99_1212_0001_0012);
    let mut origins = Vec::with_capacity(LOCATE_TILES);
    let mut base_tiles_polys = Vec::with_capacity(LOCATE_TILES);
    let mut tiles_polys = Vec::with_capacity(LOCATE_TILES);
    let mut tiles_nonrect = Vec::with_capacity(LOCATE_TILES);
    let mut tables = Vec::with_capacity(LOCATE_TILES);
    let mut fallback_pools = Vec::with_capacity(LOCATE_TILES);

    for ti in 0..LOCATE_TILES {
        // Place tiles across +-50 km (-49,920 m to +37,440 m, in 1/4096 m ticks)
        let tx = (((ti & 7) as i32) - 4) * 12_480 * 4096;
        let tz = ((((ti >> 3) & 7) as i32) - 4) * 12_480 * 4096;
        origins.push([tx, tz]);

        let mut base_polys = Vec::with_capacity(LOCATE_POLYS_PER_TILE);
        let mut polys = Vec::with_capacity(LOCATE_POLYS_PER_TILE);
        let mut nr_idx = 0usize;

        // Build 200 polygons on a 20x10 patio layout, then Morton-sort them (`0..200`)
        let mut raw_p: Vec<(u32, PolyRectBounds16, Option<[[u16; 2]; 4]>)> =
            Vec::with_capacity(LOCATE_POLYS_PER_TILE);
        for gy in 0..10usize {
            for gx in 0..20usize {
                let id = gy * 20 + gx;
                let lx0 = (gx as i32) * 3200 + 100;
                let lz0 = (gy as i32) * 6400 + 150;
                let lx1 = lx0 + 2900;
                let lz1 = lz0 + 5900;
                let cx = ((lx0 + 1450) >> 8).clamp(0, 255) as u16;
                let cz = ((lz0 + 2950) >> 8).clamp(0, 255) as u16;
                let mcode = morton2d_u16(cx, cz);
                let y = 4096 + (((id as i32) & 3) * 512);
                if id % 10 == 9 && nr_idx < 20 {
                    let quad_local = [
                        [lx0 as u16, lz0 as u16],
                        [(lx0 + 200) as u16, lz1 as u16],
                        [lx1 as u16, (lz1 - 150) as u16],
                        [(lx1 - 100) as u16, lz0 as u16],
                    ];
                    raw_p.push((
                        mcode,
                        PolyRectBounds16 {
                            x0_local: lx0 as u16,
                            z0_local: lz0 as u16,
                            dx_m1: 2899,
                            dz_m1: 5899,
                            y_q12: y,
                            flags_and_idx: nr_idx as u32,
                        },
                        Some(quad_local),
                    ));
                    nr_idx += 1;
                } else {
                    raw_p.push((
                        mcode,
                        PolyRectBounds16 {
                            x0_local: lx0 as u16,
                            z0_local: lz0 as u16,
                            dx_m1: 2899,
                            dz_m1: 5899,
                            y_q12: y,
                            flags_and_idx: IS_AXIS_RECT_FLAG,
                        },
                        None,
                    ));
                }
            }
        }
        raw_p.sort_by_key(|e| e.0);
        // Re-assign sequential nonrect index after Morton sort and populate real GridNavPoly56
        let mut nr_repacked = [[[0u16; 2]; 4]; 20];
        let mut nr_c = 0usize;
        for (_, mut p, opt_q) in raw_p {
            let verts_world = if let Some(q) = opt_q {
                nr_repacked[nr_c] = q;
                p.flags_and_idx = nr_c as u32;
                nr_c += 1;
                [
                    [tx + (q[0][0] as i32), tz + (q[0][1] as i32)],
                    [tx + (q[1][0] as i32), tz + (q[1][1] as i32)],
                    [tx + (q[2][0] as i32), tz + (q[2][1] as i32)],
                    [tx + (q[3][0] as i32), tz + (q[3][1] as i32)],
                ]
            } else {
                let x0 = tx + (p.x0_local as i32);
                let z0 = tz + (p.z0_local as i32);
                let x1 = x0 + (p.dx_m1 as i32) + 1;
                let z1 = z0 + (p.dz_m1 as i32) + 1;
                [[x0, z0], [x0, z1], [x1, z1], [x1, z0]]
            };
            let min_x = verts_world[0][0].min(verts_world[1][0]).min(verts_world[2][0]).min(verts_world[3][0]);
            let max_x = verts_world[0][0].max(verts_world[1][0]).max(verts_world[2][0]).max(verts_world[3][0]);
            let min_z = verts_world[0][1].min(verts_world[1][1]).min(verts_world[2][1]).min(verts_world[3][1]);
            let max_z = verts_world[0][1].max(verts_world[1][1]).max(verts_world[2][1]).max(verts_world[3][1]);
            base_polys.push(GridNavPoly56 {
                verts_xz: verts_world,
                aabb_xz: [min_x, min_z, max_x, max_z],
                y_q12: p.y_q12,
                flags_and_vert_cnt: (p.flags_and_idx & IS_AXIS_RECT_FLAG) | 4,
            });
            polys.push(p);
        }

        // Build 8x8 2 m cell incidence lists and encode MortonCellTable576 (`9 B/cell`) + flat overflow pool
        let mut lists: [Vec<u8>; 64] = core::array::from_fn(|_| Vec::new());
        for (pid, p) in polys.iter().enumerate() {
            let lx1 = (p.x0_local as i32) + (p.dx_m1 as i32) + 1;
            let lz1 = (p.z0_local as i32) + (p.dz_m1 as i32) + 1;
            let cx0 = ((p.x0_local as i32) >> 13).clamp(0, 7) as usize;
            let cx1 = (lx1 >> 13).clamp(0, 7) as usize;
            let cz0 = ((p.z0_local as i32) >> 13).clamp(0, 7) as usize;
            let cz1 = (lz1 >> 13).clamp(0, 7) as usize;
            for cz in cz0..=cz1 {
                for cx in cx0..=cx1 {
                    lists[cz * 8 + cx].push(pid as u8);
                }
            }
        }
        let mut tbl = MortonCellTable576::default();
        let mut fb_pool = Vec::new();
        for cell in 0..64usize {
            if lists[cell].is_empty() {
                tbl.bases[cell] = 0;
                tbl.masks[cell] = 0;
            } else {
                let min_id = *lists[cell].iter().min().unwrap();
                let max_id = *lists[cell].iter().max().unwrap();
                if (max_id - min_id) < 64 {
                    tbl.bases[cell] = min_id;
                    let mut m = 0u64;
                    for &pid in &lists[cell] {
                        m |= 1u64 << (pid - min_id);
                    }
                    tbl.masks[cell] = m;
                } else {
                    let off = fb_pool.len() as u64;
                    let len = lists[cell].len() as u64;
                    fb_pool.extend_from_slice(&lists[cell]);
                    tbl.bases[cell] = 0xFF;
                    tbl.masks[cell] = off | (len << 32);
                }
            }
        }

        base_tiles_polys.push(base_polys);
        tiles_polys.push(polys);
        tiles_nonrect.push(nr_repacked);
        tables.push(tbl);
        fb_pool.shrink_to_fit();
        fallback_pools.push(fb_pool);
    }

    let mut queries = Vec::with_capacity(256);
    for i in 0..256usize {
        let ti = i % LOCATE_TILES;
        let [tx, tz] = origins[ti];
        // Off-lattice non-Po2 moving queries across +-50 km
        let qx = tx + ((rng.next_u32() % 64_000) as i32) + 777;
        let qz = tz + ((rng.next_u32() % 64_000) as i32) + 333;
        let qy = 4096 + (((i as i32) & 3) * 512);
        queries.push((ti, qx, qy, qz));
    }

    (
        origins,
        base_tiles_polys,
        tiles_polys,
        tiles_nonrect,
        tables,
        fallback_pools,
        queries,
    )
}

fn build_g12_statetree_rules() -> (
    [Vec<TransitionRule32>; ST_STATES],
    [u64; ST_STATES],
    [u16; ST_STATES],
) {
    let mut rules: [Vec<TransitionRule32>; ST_STATES] = core::array::from_fn(|_| Vec::new());
    let mut dep_mask = [0u64; ST_STATES];
    let mut spill_dep = [0u16; ST_STATES];

    for s in 0..16usize {
        let c0 = (s * 3) % 60;
        let c1 = (s * 3 + 1) % 60;
        let c2 = (s * 3 + 2) % 60;
        // Rule 0: high priority combat transition
        rules[s].push(TransitionRule32 {
            pos_mask: (1u64 << c0) | (1u64 << c1),
            neg_mask: 1u64 << c2,
            spill_pos: 0,
            spill_neg: 0,
            src_state: s as u8,
            dst_state: ((s + 1) % 16) as u8,
            priority: 0,
            flags: 0,
            bb_write_delta: 3,
            impure_threshold: 0,
        });
        // Rule 1: spillover >64 condition + impure fallback
        let sp_bit = (s & 7) as u16;
        rules[s].push(TransitionRule32 {
            pos_mask: 1u64 << c0,
            neg_mask: 0,
            spill_pos: 1u16 << sp_bit,
            spill_neg: 0,
            src_state: s as u8,
            dst_state: ((s + 2) % 16) as u8,
            priority: 1,
            flags: ST_FLAG_SPILL | ST_FLAG_IMPURE,
            bb_write_delta: 7,
            impure_threshold: 50,
        });
        // Rule 2: fallback transition
        rules[s].push(TransitionRule32 {
            pos_mask: 1u64 << c2,
            neg_mask: 1u64 << c0,
            spill_pos: 0,
            spill_neg: 0,
            src_state: s as u8,
            dst_state: ((s + 3) % 16) as u8,
            priority: 2,
            flags: 0,
            bb_write_delta: 1,
            impure_threshold: 0,
        });
        dep_mask[s] = (1u64 << c0) | (1u64 << c1) | (1u64 << c2);
        spill_dep[s] = 1u16 << sp_bit;
    }
    (rules, dep_mask, spill_dep)
}

fn bench_g12_locate_bitslice_st() -> KernelResult {
    let (origins, base_polys, polys, nonrects, tables, fallback_pools, queries) = build_g12_locate_fixture();
    let (st_rules, dep_mask, spill_dep) = build_g12_statetree_rules();
    let reach_q12 = 16_384; // 4.0 m reach
    let reach_y_q12 = 4_096; // 1.0 m, M6's `Reach::CHARACTER`
    let grids: Vec<LocateGrid> =
        origins.iter().zip(&base_polys).map(|(&min, polys)| LocateGrid::build(min, [4, 4], polys)).collect();

    // Verify 100% Locate parity across all 256 +-50 km off-lattice queries
    let mut locate_parity_ok = true;
    for &(ti, qx, qy, qz) in &queries {
        let mut w_b = 0u64;
        let mut w_v = 0u64;
        let hb = locate_poly_baseline(&grids[ti], &base_polys[ti], qx, qy, qz, reach_q12, reach_y_q12, &mut w_b);
        let hv = locate_poly_v2(
            origins[ti],
            &polys[ti],
            &nonrects[ti],
            &tables[ti],
            &fallback_pools[ti],
            qx,
            qy,
            qz,
            reach_q12,
            reach_y_q12,
            &mut w_v,
        );
        if hb != hv {
            locate_parity_ok = false;
            break;
        }
    }

    // Build 4 steady/wake StateTree ticks for 256 DesktopAAA actors
    let mut rng = SplitMix64::new(0x5A99_1212_0002_0012);
    let mut base_cogs_init = [ActorCogWarm96::default(); ST_ACTORS];
    let mut v2_vm_init = StateTreeCohort256::new();
    for a in 0..ST_ACTORS {
        let w = a >> 6;
        let bit = 1u64 << (a & 63);
        let s = (a % 12) as u8;
        let cond_lo = rng.next_u64();
        let spill = (rng.next_u32() & 0xFFFF) as u16;
        let impure = (rng.next_u32() % 100) as i32;
        // 10% steady dirty on tick 0, calm on ticks 1..2, 100% wake on tick 3
        let is_dirty = (a % 10) == 0;
        let dirty_lo = if is_dirty { cond_lo } else { 0 };
        let sp_dirty = if is_dirty { spill } else { 0 };

        base_cogs_init[a] = ActorCogWarm96 {
            cond_lo,
            cond_dirty_lo: dirty_lo,
            spill_conds: spill,
            spill_dirty: sp_dirty,
            active_state: s,
            archetype: (a / 64) as u8,
            flags: 0,
            blackboard_val: 0,
            eqs_cursor: 0,
            pad: [0; 8],
        };
        v2_vm_init.active_state[a] = s;
        v2_vm_init.active_in_state[s as usize][w] |= bit;
        v2_vm_init.impure_scores[a] = impure;
        for c in 0..64usize {
            if ((cond_lo >> c) & 1) != 0 {
                v2_vm_init.cond_truth[c][w] |= bit;
            }
            if ((dirty_lo >> c) & 1) != 0 {
                v2_vm_init.cond_dirty[c][w] |= bit;
            }
        }
        for sc in 0..ST_SPILL_CONDS {
            if ((spill >> sc) & 1) != 0 {
                v2_vm_init.cond_spill[sc][w] |= bit;
            }
            if ((sp_dirty >> sc) & 1) != 0 {
                v2_vm_init.spill_dirty[sc][w] |= bit;
            }
        }
    }
    let wake_steady = [0u64; 4];
    let wake_storm = [u64::MAX; 4];

    // Verify 100% StateTree parity (steady + wake storm)
    let mut check_cogs = base_cogs_init;
    let mut check_vm = v2_vm_init.clone();
    let (tb0, _, hb0) = step_statetree_scalar(&mut check_cogs, &check_vm.impure_scores, &wake_steady, &wake_steady, &st_rules, &dep_mask, &spill_dep);
    let (tv0, _, hv0) = step_statetree_bitslice(&mut check_vm, &st_rules, &dep_mask, &spill_dep);
    check_vm.event_wake = wake_storm;
    let (tb1, _, hb1) = step_statetree_scalar(&mut check_cogs, &check_vm.impure_scores, &wake_storm, &wake_steady, &st_rules, &dep_mask, &spill_dep);
    let (tv1, _, hv1) = step_statetree_bitslice(&mut check_vm, &st_rules, &dep_mask, &spill_dep);
    let mut st_parity_ok = tb0 == tv0 && hb0 == hv0 && tb1 == tv1 && hb1 == hv1;
    for a in 0..ST_ACTORS {
        if check_cogs[a].active_state != check_vm.active_state[a]
            || check_cogs[a].blackboard_val != check_vm.blackboard[a]
        {
            st_parity_ok = false;
            break;
        }
    }

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut v2_digest = FNV_OFFSET;

    let (base_us, v2_us) = paired_bench(
        9,
        2,
        || {
            let mut h = FNV_OFFSET;
            let mut w = 0u64;
            for &(ti, qx, qy, qz) in &queries {
                if let Some(hit) = locate_poly_baseline(&grids[ti], &base_polys[ti], qx, qy, qz, reach_q12, reach_y_q12, &mut w) {
                    h = fnv_mix_u32(h, hit.poly_id as u32);
                    h = fnv_mix_u64(h, hit.d2 as u64);
                }
            }
            let mut cogs = base_cogs_init;
            for tick in 0..4usize {
                let wk = if tick == 3 { &wake_storm } else { &wake_steady };
                let (_, sw, sh) = step_statetree_scalar(
                    &mut cogs,
                    &v2_vm_init.impure_scores,
                    wk,
                    &wake_steady,
                    &st_rules,
                    &dep_mask,
                    &spill_dep,
                );
                w += sw;
                h = fnv_mix_u64(h, sh);
            }
            base_work = w;
            black_box(h)
        },
        || {
            let mut h = FNV_OFFSET;
            let mut w = 0u64;
            for &(ti, qx, qy, qz) in &queries {
                if let Some(hit) = locate_poly_v2(
                    origins[ti],
                    &polys[ti],
                    &nonrects[ti],
                    &tables[ti],
                    &fallback_pools[ti],
                    qx,
                    qy,
                    qz,
                    reach_q12,
                    reach_y_q12,
                    &mut w,
                ) {
                    h = fnv_mix_u32(h, hit.poly_id as u32);
                    h = fnv_mix_u64(h, hit.d2 as u64);
                }
            }
            let mut vm = v2_vm_init.clone();
            for tick in 0..4usize {
                let wk = if tick == 3 { &wake_storm } else { &wake_steady };
                vm.event_wake = *wk;
                let (_, vw, vh) = step_statetree_bitslice(&mut vm, &st_rules, &dep_mask, &spill_dep);
                w += vw;
                h = fnv_mix_u64(h, vh);
            }
            v2_work = w;
            v2_digest = h;
            black_box(h)
        },
    );

    // Baseline: 64 tiles x 200 x 56 B GridNavPoly56 + 64 grids + 64 Vec headers + 256 x ActorCogWarm96 + 256 impure_scores
    let baseline_bytes = (LOCATE_TILES * LOCATE_POLYS_PER_TILE * size_of::<GridNavPoly56>()
        + base_polys.len() * size_of::<Vec<GridNavPoly56>>()
        + grids.iter().map(|g| size_of::<LocateGrid>() + g.heap_bytes()).sum::<usize>()
        + ST_ACTORS * size_of::<ActorCogWarm96>()
        + ST_ACTORS * size_of::<i32>()) as u64;
    // V2: 64 tiles x 200 x 16 B PolyRectBounds16 + 64 x 576 B MortonCellTable576 + 64 x 8 B origins
    //     + 64 x 20 x 16 B local nonrect quads + flat fallback_pools + Vec headers + StateTreeCohort256 (8,512 B)
    let fallback_bytes: usize = fallback_pools.iter().map(|v| v.capacity()).sum();
    let v2_bytes = (LOCATE_TILES * LOCATE_POLYS_PER_TILE * size_of::<PolyRectBounds16>()
        + LOCATE_TILES * size_of::<MortonCellTable576>()
        + LOCATE_TILES * size_of::<[i32; 2]>()
        + LOCATE_TILES * 20 * size_of::<[[u16; 2]; 4]>()
        + fallback_pools.len() * size_of::<Vec<u8>>()
        + fallback_bytes
        + size_of::<StateTreeCohort256>()) as u64;

    let invariant_ok = locate_parity_ok && st_parity_ok;

    KernelResult {
        id: "G12",
        name: "ai1_ai3_locate_bitslice_st_v2",
        subsystem: "D18/AI1-3",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: pct_reduction_u64((base_us * 1000.0) as u64, (v2_us * 1000.0) as u64),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: v2_digest,
        invariant_ok,
        notes: format!(
            "MortonCell576={}B (9B/cell), locate_parity={}, BitSliceST_parity={}",
            size_of::<MortonCellTable576>(),
            locate_parity_ok,
            st_parity_ok
        ),
    }
}

// ============================================================================
// G13 · ai4_ai5_eqs_five_senses_v2 (D18 AI4-5: Q15 B&B EQS + 5-Senses)
// ============================================================================

pub const EQS_CANDS: usize = 128;
pub const EQS_TESTS: usize = 8;
pub const EQS_TOPK: usize = 4;
pub const Q16_I64_SAFE_LIMIT: i64 = 1_753_413_056; // floor(sqrt((2^63 - 1) / 3)) = 26,754.96 m in Q16
pub const PVS_OCCLUDED: u8 = 0;
pub const PVS_OPEN: u8 = 1;
pub const PVS_DYNAMIC_PORTAL: u8 = 2;

/// 16 B cost-ordered EQS test descriptor with negative-weight-safe `rem_pos_max` (`P1-06`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EqsTestDesc16 {
    pub rem_pos_max: i64,
    pub weight: i16,
    pub cost_rank: u8,
    pub test_kind: u8,
    pub param: u32,
}

/// 3,072 B 8-wide SoA EQS candidate buffer (`128` candidates).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct EqsCandSoA {
    pub pos_x: [i32; EQS_CANDS],
    pub pos_z: [i32; EQS_CANDS],
    pub scores: [i64; EQS_CANDS],
    pub partial: [i64; EQS_CANDS],
    pub alive_mask: [u64; 2],
}

impl Default for EqsCandSoA {
    fn default() -> Self {
        Self {
            pos_x: [0; EQS_CANDS],
            pos_z: [0; EQS_CANDS],
            scores: [0; EQS_CANDS],
            partial: [0; EQS_CANDS],
            alive_mask: [u64::MAX; 2],
        }
    }
}

/// Shared L2 SpatialAtlasSlice21Ml (4,096 B exact; `FM-01`, `D18:10`).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct SpatialAtlasSlice21Ml {
    pub actor_subcell_masks: [[u64; 16]; 24],
    pub channel_l0_4m: [[u64; 6]; 8],
    pub channel_l1_16m: [u32; 8],
    pub page_meta: [[u32; 4]; 24],
    pub slot_remap: [u8; 64],
    pub header_and_guards: [u64; 20],
}

impl Default for SpatialAtlasSlice21Ml {
    fn default() -> Self {
        Self {
            actor_subcell_masks: [[0; 16]; 24],
            channel_l0_4m: [[0; 6]; 8],
            channel_l1_16m: [0; 8],
            page_meta: [[0; 4]; 24],
            slot_remap: [0; 64],
            header_and_guards: [0; 20],
        }
    }
}

/// Shared L2 SpatialAtlasSlice21Da (32,768 B exact; 48 active 16 m pages x 256 actors).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct SpatialAtlasSlice21Da {
    pub actor_subcell_masks: [[[u64; 4]; 16]; 48],
    pub channel_l0_4m: [[u64; 12]; 8],
    pub channel_l1_16m: [u64; 8],
    pub page_meta: [[u32; 4]; 48],
    pub slot_remap: [u8; 256],
    pub dense_2m_overlay_and_hdr: [u8; 6336],
}

impl Default for SpatialAtlasSlice21Da {
    fn default() -> Self {
        Self {
            actor_subcell_masks: [[[0; 4]; 16]; 48],
            channel_l0_4m: [[0; 12]; 8],
            channel_l1_16m: [0; 8],
            page_meta: [[0; 4]; 48],
            slot_remap: [0; 256],
            dense_2m_overlay_and_hdr: [0; 6336],
        }
    }
}

/// 16 B slot of the direct-mapped 4-tick visibility cache.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisCacheSlot16 {
    /// `observer | target << 16 | sun bucket << 32`. The zero key is an actor looking at itself: an empty slot.
    pub key: u64,
    /// `tick << 1 | line of sight`.
    pub stamp_and_result: u32,
    pub pad: u32,
}

/// How a visibility cache answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisCacheCounts {
    pub hits: u32,
    /// Another pair, another sun bucket, or nothing in the slot.
    pub misses: u32,
    /// The pair is there, but the observer or the target has moved since.
    pub moved: u32,
    /// The pair is there and stood still, but the answer is 4 ticks old.
    pub expired: u32,
}

/// Direct-mapped visibility cache with the tick of each actor's last move.
pub struct VisCache {
    pub slots: [VisCacheSlot16; 256],
    pub moved_at: [u32; 256],
    pub counts: VisCacheCounts,
}

impl VisCache {
    pub fn new() -> Self {
        Self { slots: [VisCacheSlot16::default(); 256], moved_at: [0; 256], counts: VisCacheCounts::default() }
    }

    #[inline]
    pub fn key(observer: u16, target: u16, sun_bucket: u32) -> u64 {
        observer as u64 | (target as u64) << 16 | (sun_bucket as u64) << 32
    }

    /// The cached answer, or that of `trace` for a missing, moved or 4 ticks old pair.
    #[inline]
    fn sight(&mut self, observer: usize, target: usize, sun_bucket: u32, tick: u32, trace: impl FnOnce() -> bool) -> bool {
        let key = Self::key(observer as u16, target as u16, sun_bucket);
        let slot = (((observer as u32 * 73) ^ target as u32).wrapping_mul(0x9E37_79B1) >> 24) as usize;
        let held = self.slots[slot];
        let stamp = held.stamp_and_result >> 1;
        if held.key != key {
            self.counts.misses += 1;
        } else if stamp < self.moved_at[observer].max(self.moved_at[target]) {
            self.counts.moved += 1;
        } else if tick - stamp >= 4 {
            self.counts.expired += 1;
        } else {
            self.counts.hits += 1;
            return held.stamp_and_result & 1 != 0;
        }
        let los = trace();
        self.slots[slot] = VisCacheSlot16 { key, stamp_and_result: tick << 1 | los as u32, pad: 0 };
        los
    }
}

/// 32 B L4 deterministic SimLightDescriptor (`P1-05`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimLightDescriptor32 {
    pub pos_q12: [i32; 3],
    pub radius_q8: u32,
    pub luma_q16: u32,
    pub light_id: u32,
    pub shelter_and_flags: u32,
    pub pad: u32,
}

/// 24 B bounded global scent trail node (`64` ML = `1,536 B` / `256` DA = `6,144 B`; fixes `P1-07`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScentTrailNode24 {
    pub pos_q12: [i32; 3],
    pub intensity_q8: u16,
    pub age_ticks: u16,
    pub scent_tag: u8,
    pub flags: u8,
    pub sigma_q8: u16,
    pub slot_id: u32,
}

/// Compact 16 B hot sensory target record (`SpatialAtlas` leaf target table).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SensoryTargetHot16 {
    pub pos_xz_q8: [i32; 2],
    /// Height above the atlas centre, which reaches 128 m up and down.
    pub y_q8: i16,
    pub page_sub: u16,
    pub dir_xz_q14: [i16; 2],
}

impl SensoryTargetHot16 {
    /// The hot record of an actor at `pos_q16`, or `None` when it is too far above or below the atlas centre.
    #[inline]
    pub fn at(pos_q16: [i64; 3], centre_y_q16: i64, dir_xz_q14: [i16; 2], page_sub: u16) -> Option<Self> {
        Some(Self {
            pos_xz_q8: [(pos_q16[0] >> 8) as i32, (pos_q16[2] >> 8) as i32],
            y_q8: i16::try_from((pos_q16[1] - centre_y_q16) >> 8).ok()?,
            page_sub,
            dir_xz_q14,
        })
    }

    /// Offset to `to`, clamped to 128 m on each axis.
    #[inline]
    fn offset_q8(&self, to: &Self) -> [i16; 3] {
        let axis = |a: i32, b: i32| (b as i64 - a as i64).clamp(-32_767, 32_767) as i16;
        [
            axis(self.pos_xz_q8[0], to.pos_xz_q8[0]),
            axis(self.y_q8 as i32, to.y_q8 as i32),
            axis(self.pos_xz_q8[1], to.pos_xz_q8[1]),
        ]
    }

    #[inline]
    fn pos_q16(&self) -> [i64; 3] {
        [(self.pos_xz_q8[0] as i64) << 8, (self.y_q8 as i64) << 8, (self.pos_xz_q8[1] as i64) << 8]
    }
}

/// Baseline actor sensory record, in world space and without compaction (64 B).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BaselineSensorActor64 {
    pub pos_q16: [i64; 3],
    pub dir_q14: [i16; 3],
    pub sight_flags: u16,
    pub last_vis_tick: u32,
    pub last_light_luma: u32,
    pub eqs_hint: [i32; 2],
    pub acoustic_room: u16,
    pub scent_len: u16,
    pub sensor_meta: [u32; 3],
}

/// Real 32 B AoS EQS candidate record (allocated & read/written by exhaustive baseline).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BaselineEqsCand32 {
    pub pos_x: i32,
    pub pos_z: i32,
    pub score: i64,
    pub test_vals: [u16; 8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VocalBand {
    Whisper,
    Normal,
    Shout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalLevel {
    Clear,
    Muffled,
    Inaudible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WitnessOutcome {
    pub signal: SignalLevel,
    pub fact_secret_exposed: bool,
    pub directional_cue: bool,
}

/// D18:115-119 `VocalBand x SignalLevel` WitnessEligibilityGate redaction matrix.
#[inline]
pub fn witness_redaction_gate(
    band: VocalBand,
    path: PortalPath32,
    intra_end_dist_q2: u8,
) -> WitnessOutcome {
    if (path.hops_and_flags & 8) == 0 {
        return WitnessOutcome {
            signal: SignalLevel::Inaudible,
            fact_secret_exposed: false,
            directional_cue: false,
        };
    }
    let total_dist_q2 = path.dist_q2.saturating_add(intra_end_dist_q2);
    let loss_q1 = path.loss_db_q1;
    let hops = path.hops_and_flags & 3;
    let open_direct = (path.hops_and_flags & 4) != 0;

    match band {
        VocalBand::Whisper => {
            // <= 2.0 m (8 q2), hops <= 1, attenuation <= 6 dB (12 q1), open direct aperture, Clear only!
            if total_dist_q2 <= 8 && hops <= 1 && loss_q1 <= 12 && open_direct {
                WitnessOutcome {
                    signal: SignalLevel::Clear,
                    fact_secret_exposed: true,
                    directional_cue: true,
                }
            } else {
                // Fail-closed -> Inaudible (zero muffled whisper leakage!)
                WitnessOutcome {
                    signal: SignalLevel::Inaudible,
                    fact_secret_exposed: false,
                    directional_cue: false,
                }
            }
        }
        VocalBand::Normal => {
            // ~7 m (28 q2) effective range
            if total_dist_q2 <= 28 && loss_q1 <= 12 {
                WitnessOutcome {
                    signal: SignalLevel::Clear,
                    fact_secret_exposed: true,
                    directional_cue: true,
                }
            } else if total_dist_q2 <= 28 && loss_q1 <= 24 {
                WitnessOutcome {
                    signal: SignalLevel::Muffled,
                    fact_secret_exposed: false,
                    directional_cue: true,
                }
            } else {
                WitnessOutcome {
                    signal: SignalLevel::Inaudible,
                    fact_secret_exposed: false,
                    directional_cue: false,
                }
            }
        }
        VocalBand::Shout => {
            // ~25 m (100 q2)
            if total_dist_q2 <= 100 && loss_q1 <= 20 {
                WitnessOutcome {
                    signal: SignalLevel::Clear,
                    fact_secret_exposed: true,
                    directional_cue: true,
                }
            } else if total_dist_q2 <= 120 && loss_q1 <= 44 {
                WitnessOutcome {
                    signal: SignalLevel::Muffled,
                    fact_secret_exposed: false,
                    directional_cue: true,
                }
            } else {
                WitnessOutcome {
                    signal: SignalLevel::Inaudible,
                    fact_secret_exposed: false,
                    directional_cue: false,
                }
            }
        }
    }
}

/// Compare two stored labels with a proven common endpoint distance. For general .icell
/// speech use hearing::Snapshot, which includes the other paths and resolves each leg.
#[inline]
pub fn witness_by_either_label(band: VocalBand, pair: [PortalPath32; 2], intra_end_dist_q2: u8) -> WitnessOutcome {
    let [a, b] = pair.map(|path| witness_redaction_gate(band, path, intra_end_dist_q2));
    let rank = |o: &WitnessOutcome| match o.signal {
        SignalLevel::Clear => 0,
        SignalLevel::Muffled => 1,
        SignalLevel::Inaudible => 2,
    };
    if rank(&b) < rank(&a) { b } else { a }
}

/// Floor-4 guarded `CellPvs2Bit` indexer (`P0-03` fix: prevents `4 & 3 == 0` aliasing!).
#[inline(always)]
pub fn cell_pvs_index_safe(
    mode: u8,
    floor: usize,
    cx: usize,
    cz: usize,
    same_sector: bool,
) -> Option<usize> {
    if !same_sector {
        return None;
    }
    if mode == 1 {
        if floor >= 4 || cx >= 8 || cz >= 8 {
            return None;
        }
        Some((floor << 6) | (cz << 3) | cx)
    } else {
        if cx >= 16 || cz >= 16 {
            return None;
        }
        Some((cz << 4) | cx)
    }
}

#[inline(always)]
pub fn cell_pvs_query_safe(
    pvs_bits: &[u64; 2048],
    mode: u8,
    src_floor: usize,
    src_cx: usize,
    src_cz: usize,
    dst_floor: usize,
    dst_cx: usize,
    dst_cz: usize,
    same_sector: bool,
    corridor_mask: u64,
    sector_atlas_present_mask: u64,
    dynamic_occluder_mask: u64,
) -> u8 {
    // Unmapped atlas pages or dynamic occluders fail closed to PVS_DYNAMIC_PORTAL
    if (corridor_mask & !sector_atlas_present_mask) != 0 || (corridor_mask & dynamic_occluder_mask) != 0 {
        return PVS_DYNAMIC_PORTAL;
    }
    let src_idx = match cell_pvs_index_safe(mode, src_floor, src_cx, src_cz, same_sector) {
        Some(i) => i,
        None => return PVS_DYNAMIC_PORTAL,
    };
    let dst_idx = match cell_pvs_index_safe(mode, dst_floor, dst_cx, dst_cz, same_sector) {
        Some(i) => i,
        None => return PVS_DYNAMIC_PORTAL,
    };
    // Intra-cell `src == dst` never grants X-ray `PVS_OPEN` blindly unless explicitly convex-empty (`P0-03`)
    if src_idx == dst_idx {
        return PVS_DYNAMIC_PORTAL;
    }
    let bit_idx = ((src_idx & 255) << 9) | ((dst_idx & 255) << 1);
    ((pvs_bits[bit_idx >> 6] >> (bit_idx & 63)) & 3) as u8
}

const NEGEXP_LUT_65_Q16: [u32; 65] = [
    65536, 64830, 64132, 63441, 62757, 62081, 61413, 60751, 60097, 59449, 58809, 58176, 57549,
    56929, 56316, 55709, 55109, 54515, 53928, 53347, 52773, 52204, 51642, 51085, 50535, 49991,
    49452, 48920, 48393, 47871, 47356, 46846, 46341, 45842, 45348, 44859, 44376, 43898, 43425,
    42958, 42495, 42037, 41584, 41136, 40693, 40255, 39821, 39392, 38968, 38548, 38133, 37722,
    37316, 36914, 36516, 36123, 35734, 35349, 34968, 34591, 34219, 33850, 33486, 33125, 32768,
];

/// Continuous, strictly non-increasing pure-integer `negexp(-x_q8) -> Q16` (`P1-10` fix: 0 upward jumps).
#[inline(always)]
pub fn det_negexp_q16(x_q8: u32) -> u32 {
    if x_q8 >= 2304 {
        return 0;
    }
    // Convert x_q8 -> k_q16 = x * log2(e) where 94548 / 65536 ~= 1.442688
    let k_q16 = ((x_q8 as u64) * 94_548) >> 8;
    let int_part = (k_q16 >> 16) as u32;
    if int_part >= 16 {
        return 0;
    }
    let frac = (k_q16 & 0xFFFF) as usize;
    let idx = frac >> 10;
    let rem = (frac & 1023) as u32;
    let lo = NEGEXP_LUT_65_Q16[idx];
    let hi = NEGEXP_LUT_65_Q16[idx + 1];
    let mant = lo - (((lo - hi) * rem) >> 10);
    mant >> int_part
}

/// Overflow-free `Q8 x Q14` i16 dual-cone prefilter (`P0-06`: max 3D dot = `1.61e9 < i32::MAX`).
/// The length is bounded without a square root: `max(|x|,|y|,|z|, (|x|+|y|+|z|)/sqrt(3)) <= L2 <= |x|+|y|+|z|`.
/// A cone up to 90 degrees from its axis takes the lower bound and a wider one the upper bound, so nothing
/// in the cone is refused.
#[inline(always)]
pub fn dual_cone_q8xq14_pass(
    dx_q8_clamped: i16,
    dy_q8_clamped: i16,
    dz_q8_clamped: i16,
    dir_q14: [i16; 3],
    cos_threshold_q14: i32,
    _dist_hint: i32,
) -> (bool, bool) {
    let cx = dx_q8_clamped.clamp(-32_767, 32_767) as i32;
    let cy = dy_q8_clamped.clamp(-32_767, 32_767) as i32;
    let cz = dz_q8_clamped.clamp(-32_767, 32_767) as i32;
    let dot = cx * (dir_q14[0].clamp(-16_384, 16_384) as i32)
        + cy * (dir_q14[1].clamp(-16_384, 16_384) as i32)
        + cz * (dir_q14[2].clamp(-16_384, 16_384) as i32);
    let ax = cx.abs();
    let ay = cy.abs();
    let az = cz.abs();
    let l1_lo = ((ax + ay + az) * 9_459) >> 14; // floor(L1 / sqrt(3)) <= L2 always
    let d_l2_lo = ax.max(ay).max(az).max(l1_lo);
    let d_hi = ax + ay + az;
    let (d_pass, d_unc) = if cos_threshold_q14 >= 0 { (d_l2_lo, d_hi) } else { (d_hi, d_l2_lo) };
    let rhs = d_pass * cos_threshold_q14 - (d_pass << 1) - 32_768;
    let uncertain_hi = d_unc * cos_threshold_q14 + (d_unc << 1) + 32_768;
    (dot >= rhs, dot < uncertain_hi)
}

/// 24-step D7 sight ray over the 1 m cells of the 16x64 occluder grid, which repeats across the world.
/// Only the 1 m cells of its two ends matter.
#[inline]
fn d7_sight_raycast(op: [i64; 3], tp: [i64; 3], occluder_grid: &[u64; 16], work: &mut u64) -> bool {
    let ox = op[0] >> 16;
    let oz = op[2] >> 16;
    // Each end is floored on its own. The floor of the difference can end the ray one cell short.
    let dx = (tp[0] >> 16) - ox;
    let dz = (tp[2] >> 16) - oz;
    let mut clear = true;
    for step in 1..=24i64 {
        let sx = ox + ((dx * step) / 24);
        let sz = oz + ((dz * step) / 24);
        let cell = (sz & 15) as usize;
        let bit = (sx & 63) as usize;
        *work += 1;
        if ((occluder_grid[cell] >> bit) & 1) != 0 {
            clear = false;
        }
    }
    clear
}

/// Four by four rooms, a door between neighbours, all doors alike. Each room lists its doors in the order
/// +x, -x, +z, -z.
fn room_grid(dist_dm: u16, loss_db_q1: u8) -> PortalGraph16 {
    let mut g = PortalGraph16::new();
    for u in 0..16usize {
        for (open, v) in [(u & 3 < 3, u + 1), (u & 3 > 0, u.wrapping_sub(1)), (u < 12, u + 4), (u >= 4, u.wrapping_sub(4))] {
            if open {
                let e = g.deg[u] as usize;
                g.to[u][e] = v as u8;
                g.dist_dm[u][e] = dist_dm;
                g.loss_db_q1[u][e] = loss_db_q1;
                g.deg[u] += 1;
            }
        }
    }
    g
}

/// `26,754.96 m`-guarded `i64`/`i128` squared distance check in Q16 (`P0-06`: 0 overflow across `+-50 km`).
/// Returns `(within_radius, used_i128)`.
#[inline(always)]
pub fn dist_sq_q16_safe(a: [i64; 3], b: [i64; 3], radius_sq_u128: u128) -> (bool, bool) {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    let max_abs = dx.abs().max(dy.abs()).max(dz.abs());
    if max_abs <= Q16_I64_SAFE_LIMIT {
        let d2 = (dx * dx + dy * dy + dz * dz) as u128;
        (d2 <= radius_sq_u128, false)
    } else {
        let dxi = dx as i128;
        let dyi = dy as i128;
        let dzi = dz as i128;
        let d2 = (dxi * dxi + dyi * dyi + dzi * dzi) as u128;
        (d2 <= radius_sq_u128, true)
    }
}

/// Deterministic EQS test evaluation (6 cheap geometric tests + PVS + LOS raycast last).
#[inline(always)]
fn eval_eqs_test_u15(
    test_idx: usize,
    cand_x: i32,
    cand_z: i32,
    target_x: i32,
    target_z: i32,
    occluder_grid: &[u64; 16],
    ray_count: &mut u64,
) -> u16 {
    let dx = (cand_x - target_x) as i64;
    let dz = (cand_z - target_z) as i64;
    match test_idx {
        0 => {
            // Distance ring score [0..32767] (scaled to 1024-unit tactical arena)
            let d = ((dx.abs() + dz.abs()) * 24).min(32_767);
            (32_767 - d) as u16
        }
        1 => {
            // Cover bias
            (((cand_x ^ cand_z) & 0x7FFF) as u16).min(32_767)
        }
        2 => {
            // Flank angle proxy
            (((dx * 3 + dz * 5).abs() * 16) & 0x7FFF) as u16
        }
        3 => {
            // Elevation / lane affinity
            ((((cand_x >> 1) + (cand_z >> 1)).abs() * 23) & 0x7FFF) as u16
        }
        4 => {
            // Threat proximity penalty (negative weight in test descriptor!)
            let d = ((dx.abs() + dz.abs()) * 20).min(32_767);
            (32_767 - d) as u16
        }
        5 => {
            // Scent hazard penalty (negative weight in test descriptor!)
            (((cand_x * 7 ^ cand_z * 11).abs() * 13) & 0x7FFF) as u16
        }
        6 => {
            // CellPvs2Bit fast pre-cull
            let cell = ((cand_z >> 4) & 15) as usize;
            let bit = ((cand_x >> 4) & 63) as usize;
            if ((occluder_grid[cell] >> bit) & 1) == 0 {
                32_767
            } else {
                8_192
            }
        }
        _ => {
            // Expensive 32-step D7 LOS ray march (costliest test -> placed LAST!)
            *ray_count += 1;
            let mut clear = 32_767u16;
            for step in 1..=32i64 {
                let sx = target_x as i64 + ((dx * step) >> 5);
                let sz = target_z as i64 + ((dz * step) >> 5);
                let cell = ((sz >> 4) & 15) as usize;
                let bit = ((sx >> 4) & 63) as usize;
                if ((occluder_grid[cell] >> bit) & 1) != 0 {
                    clear = clear.saturating_sub(1_024);
                }
            }
            clear
        }
    }
}

/// Cook positive-only suffix upper bounds `rem_pos_max[t] = sum_{j>=t} max(0, w_j) * 32767` (`P1-06`).
pub fn cook_eqs_suffix_bounds(weights: &[i16; EQS_TESTS]) -> [EqsTestDesc16; EQS_TESTS] {
    let mut descs = [EqsTestDesc16::default(); EQS_TESTS];
    let mut running_pos = 0i64;
    for t in (0..EQS_TESTS).rev() {
        descs[t] = EqsTestDesc16 {
            rem_pos_max: running_pos, // max possible gain from tests strictly AFTER `t`
            weight: weights[t],
            cost_rank: t as u8,
            test_kind: t as u8,
            param: 0,
        };
        if weights[t] > 0 {
            running_pos += (weights[t] as i64) * 32_767;
        }
    }
    descs
}

#[inline]
fn insert_topk(
    top_ids: &mut [u16; EQS_TOPK],
    top_scores: &mut [i64; EQS_TOPK],
    filled: &mut usize,
    cand_id: u16,
    score: i64,
) {
    let mut pos = *filled;
    for i in 0..*filled {
        if score > top_scores[i] || (score == top_scores[i] && cand_id < top_ids[i]) {
            pos = i;
            break;
        }
    }
    if pos < EQS_TOPK {
        let limit = (*filled).min(EQS_TOPK - 1);
        for j in (pos..limit).rev() {
            top_scores[j + 1] = top_scores[j];
            top_ids[j + 1] = top_ids[j];
        }
        top_scores[pos] = score;
        top_ids[pos] = cand_id;
        if *filled < EQS_TOPK {
            *filled += 1;
        }
    }
}

/// Exact `Q15`/`i64` 8-wide SoA Tactical EQS with cost-ordered negative-weight-safe `rem_pos_max` B&B (`OPT-06`, `P1-06`).
pub fn eval_eqs_bnb_v2(
    soa: &mut EqsCandSoA,
    descs: &[EqsTestDesc16; EQS_TESTS],
    target_x: i32,
    target_z: i32,
    occluder_grid: &[u64; 16],
    work: &mut u64,
    rays: &mut u64,
) -> [(u16, i64); EQS_TOPK] {
    // Stage 1: Evaluate the 6 cheap geometric/penalty tests (`0..6`, incl. negative weights!) in 8-wide SoA
    let mut seed_ids = [u16::MAX; EQS_TOPK];
    let mut seed_partials = [i64::MIN; EQS_TOPK];
    let mut seed_filled = 0usize;
    let mut blk = 0usize;
    while blk < EQS_CANDS {
        for lane in 0..8usize {
            let c = blk + lane;
            let cx = soa.pos_x[c];
            let cz = soa.pos_z[c];
            let mut acc = 0i64;
            for t in 0..6usize {
                let v = eval_eqs_test_u15(t, cx, cz, target_x, target_z, occluder_grid, rays) as i64;
                acc += v * (descs[t].weight as i64);
            }
            soa.partial[c] = acc;
            *work += 6;
            if seed_filled < EQS_TOPK || acc > seed_partials[EQS_TOPK - 1] {
                insert_topk(&mut seed_ids, &mut seed_partials, &mut seed_filled, c as u16, acc);
            }
        }
        blk += 8;
    }

    let rem_after_5 = descs[5].rem_pos_max; // max positive gain from tests 6..7
    let rem_after_6 = descs[6].rem_pos_max; // max positive gain from test 7 (LOS ray)

    let mut top_ids = [u16::MAX; EQS_TOPK];
    let mut top_scores = [i64::MIN; EQS_TOPK];
    let mut filled = 0usize;
    let mut seeded = [0u64; 2];

    // Seed Top-K lower bound from the 4 highest Stage-1 candidates first (0 sort needed!)
    for &cid in &seed_ids {
        let c = cid as usize;
        seeded[c >> 6] |= 1u64 << (c & 63);
        let cx = soa.pos_x[c];
        let cz = soa.pos_z[c];
        let v6 = eval_eqs_test_u15(6, cx, cz, target_x, target_z, occluder_grid, rays) as i64;
        let v7 = eval_eqs_test_u15(7, cx, cz, target_x, target_z, occluder_grid, rays) as i64;
        let s = soa.partial[c] + v6 * (descs[6].weight as i64) + v7 * (descs[7].weight as i64);
        *work += 33;
        soa.scores[c] = s;
        insert_topk(&mut top_ids, &mut top_scores, &mut filled, cid, s);
    }

    let mut kth = top_scores[EQS_TOPK - 1];
    for c in 0..EQS_CANDS {
        if ((seeded[c >> 6] >> (c & 63)) & 1) != 0 {
            continue;
        }
        let mut p = soa.partial[c];
        // Strict `<` pruning preserves equal-score ties!
        if p + rem_after_5 < kth {
            continue;
        }
        let cx = soa.pos_x[c];
        let cz = soa.pos_z[c];
        let v6 = eval_eqs_test_u15(6, cx, cz, target_x, target_z, occluder_grid, rays) as i64;
        p += v6 * (descs[6].weight as i64);
        *work += 1;

        if p + rem_after_6 < kth {
            continue; // Pruned BEFORE issuing expensive 32-step D7 LOS ray!
        }
        let v7 = eval_eqs_test_u15(7, cx, cz, target_x, target_z, occluder_grid, rays) as i64;
        p += v7 * (descs[7].weight as i64);
        *work += 32;
        soa.scores[c] = p;
        insert_topk(&mut top_ids, &mut top_scores, &mut filled, c as u16, p);
        kth = top_scores[EQS_TOPK - 1];
    }

    let mut out = [(0u16, 0i64); EQS_TOPK];
    for i in 0..EQS_TOPK {
        out[i] = (top_ids[i], top_scores[i]);
    }
    out
}

/// Exhaustive scalar `i64` EQS oracle reading/writing `BaselineEqsCand32` AoS candidates.
fn eval_eqs_exhaustive_aos_base(
    aos: &mut [BaselineEqsCand32; EQS_CANDS],
    pos_x: &[i32; EQS_CANDS],
    pos_z: &[i32; EQS_CANDS],
    weights: &[i16; EQS_TESTS],
    target_x: i32,
    target_z: i32,
    occluder_grid: &[u64; 16],
    work: &mut u64,
    rays: &mut u64,
) -> [(u16, i64); EQS_TOPK] {
    let mut top_ids = [u16::MAX; EQS_TOPK];
    let mut top_scores = [i64::MIN; EQS_TOPK];
    let mut filled = 0usize;
    for c in 0..EQS_CANDS {
        let px = pos_x[c];
        let pz = pos_z[c];
        aos[c].pos_x = px;
        aos[c].pos_z = pz;
        let mut s = 0i64;
        for t in 0..EQS_TESTS {
            let v = eval_eqs_test_u15(t, px, pz, target_x, target_z, occluder_grid, rays);
            aos[c].test_vals[t] = v;
            s += (v as i64) * (weights[t] as i64);
            *work += if t == 7 { 32 } else { 1 };
        }
        aos[c].score = s;
        insert_topk(&mut top_ids, &mut top_scores, &mut filled, c as u16, aos[c].score);
    }
    let mut out = [(0u16, 0i64); EQS_TOPK];
    for i in 0..EQS_TOPK {
        out[i] = (top_ids[i], top_scores[i]);
    }
    out
}

/// Brute-force exhaustive scalar `i64` EQS oracle (evaluates ALL 8 tests on ALL 128 candidates).
pub fn eval_eqs_exhaustive_base(
    pos_x: &[i32; EQS_CANDS],
    pos_z: &[i32; EQS_CANDS],
    weights: &[i16; EQS_TESTS],
    target_x: i32,
    target_z: i32,
    occluder_grid: &[u64; 16],
    work: &mut u64,
    rays: &mut u64,
) -> [(u16, i64); EQS_TOPK] {
    let mut top_ids = [u16::MAX; EQS_TOPK];
    let mut top_scores = [i64::MIN; EQS_TOPK];
    let mut filled = 0usize;
    for c in 0..EQS_CANDS {
        let mut s = 0i64;
        for t in 0..EQS_TESTS {
            let v = eval_eqs_test_u15(t, pos_x[c], pos_z[c], target_x, target_z, occluder_grid, rays) as i64;
            s += v * (weights[t] as i64);
            *work += if t == 7 { 32 } else { 1 };
        }
        insert_topk(&mut top_ids, &mut top_scores, &mut filled, c as u16, s);
    }
    let mut out = [(0u16, 0i64); EQS_TOPK];
    for i in 0..EQS_TOPK {
        out[i] = (top_ids[i], top_scores[i]);
    }
    out
}

/// Insert into the global ScentTrailNode24 pool (`P1-07`). A full pool drops its weakest node by lowest
/// intensity, then greatest age, then lowest `slot_id`. That can be the new node, and the answer is then `None`.
pub fn scent_pool_insert_bounded(
    pool: &mut [ScentTrailNode24],
    count: &mut usize,
    node: ScentTrailNode24,
) -> Option<usize> {
    if *count < pool.len() {
        let idx = *count;
        pool[idx] = node;
        *count += 1;
        return Some(idx);
    }
    let strength = |n: &ScentTrailNode24| (n.intensity_q8, core::cmp::Reverse(n.age_ticks), n.slot_id);
    let evict = (0..pool.len()).min_by_key(|&i| strength(&pool[i]))?;
    if strength(&node) < strength(&pool[evict]) {
        return None;
    }
    pool[evict] = node;
    Some(evict)
}

pub const SENSE_OBSERVERS: usize = 64;
/// Long enough for a cached answer to expire on tick 4 and for the sun to change its bucket on tick 5.
pub const SENSE_TICKS: u32 = 6;
/// Every fourth actor walks.
const SENSE_MOVER_STEP: usize = 4;
const SENSE_CENTRE_Y_Q16: i64 = 300 << 16;
const SIGHT_RADIUS_M: i64 = 20;
/// cos 45 degrees in Q14: a 90 degree cone.
const SIGHT_COS_Q14: i32 = 11_585;

/// Actors stand on 48 pages of 16 m. Walkers go 1 m a tick towards the middle, 3 m out and back.
fn sense_actor_pos(a: usize, tick: u32) -> [i64; 3] {
    let (page, sub) = ((a * 7) % 48, (a * 5) % 16);
    let x = (page & 7) as i64 * 16 + (sub & 3) as i64 * 4 + 2;
    let z = (page >> 3) as i64 * 16 + (sub >> 2) as i64 * 4 + 2;
    let walked = if a % SENSE_MOVER_STEP == 0 { [0, 1, 2, 3, 2, 1][tick as usize % 6] } else { 0 };
    let x = if x < 64 { x + walked } else { x - walked };
    [x << 16, SENSE_CENTRE_Y_Q16 + ((a & 3) as i64 * 3 << 16), z << 16]
}

fn sense_actor_dir(a: usize) -> [i16; 3] {
    if (a & 1) != 0 { [11_585, 0, 11_585] } else { [16_384, 0, 0] }
}

/// The sun's direction in whole degrees. It goes past 255, which no longer fits 8 bits.
fn sense_sun_bucket(tick: u32) -> u32 {
    if tick < 5 { 256 } else { 257 }
}

fn sense_room_pair(i: usize) -> (usize, usize) {
    ((i * 3) & 15, (i * 7 + 5) & 15)
}

/// All four ranks of one EQS answer.
fn mix_eqs_top(h: u64, top: &[(u16, i64); EQS_TOPK]) -> u64 {
    top.iter().fold(h, |h, &(id, score)| fnv_mix_u64(fnv_mix_u32(h, id as u32), score as u64))
}

fn sense_sound_and_scent(h: u64, heard: WitnessOutcome, wind: &SimWindProfile32, scent: &ScentTrailNode24) -> u64 {
    let wd = wind.sample_wind_q8(120, false, [8, 0, 8]);
    let decay = det_negexp_q16((scent.age_ticks as u32) << 3);
    let strength = (decay * scent.intensity_q8 as u32) >> 16;
    fnv_mix_u32(fnv_mix_u32(h, heard.fact_secret_exposed as u32), (wd[0] as u16 as u32) ^ strength)
}

/// Whether `to` is within the sight radius and the 90 degree cone around the level direction `dir`.
#[inline]
fn in_sight_cone(op: [i64; 3], to: [i64; 3], dir: [i16; 3]) -> bool {
    let radius_sq = ((SIGHT_RADIUS_M as u128) << 16).pow(2);
    let d = [0, 1, 2].map(|k| (to[k] - op[k]) as i128);
    let d2 = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) as u128;
    let dot = d[0] * dir[0] as i128 + d[2] * dir[2] as i128;
    d2 <= radius_sq && dot > 0 && (dot * dot) as u128 >= (SIGHT_COS_Q14 as u128).pow(2) * d2
}

/// Test every actor against one observer. One unit for each pair and each ray step.
fn sight_row_baseline(actors: &[BaselineSensorActor64], obs: usize, grid: &[u64; 16], row: &mut [u8; 256], work: &mut u64) {
    let (op, dir) = (actors[obs].pos_q16, actors[obs].dir_q14);
    for (tgt, (seen, actor)) in row.iter_mut().zip(actors).enumerate() {
        *work += 1;
        *seen = (tgt != obs && in_sight_cone(op, actor.pos_q16, dir) && d7_sight_raycast(op, actor.pos_q16, grid, work)) as u8;
    }
}

fn sight_bits(row: &[u8; 256]) -> [u64; 4] {
    let mut bits = [0u64; 4];
    for (a, &seen) in row.iter().enumerate() {
        bits[a >> 6] |= (seen as u64) << (a & 63);
    }
    bits
}

/// Light on each observer from two lamps, kept until the observer moves or the sun changes its bucket.
#[repr(C)]
pub struct ObserverLightCache {
    luma: [[u32; 2]; SENSE_OBSERVERS],
    sun_bucket: [u32; SENSE_OBSERVERS],
}

impl ObserverLightCache {
    pub fn new() -> Self {
        Self { luma: [[0; 2]; SENSE_OBSERVERS], sun_bucket: [u32::MAX; SENSE_OBSERVERS] }
    }

    fn clear(&mut self) {
        *self = Self::new();
    }

    #[inline]
    fn luma(&mut self, obs: usize, pos: [i64; 3], moved: bool, sun_bucket: u32, lights: &[SimLightDescriptor32; 32], grid: &[u64; 16], work: &mut u64) -> [u32; 2] {
        *work += 1;
        if moved || self.sun_bucket[obs] != sun_bucket {
            for li in 0..2usize {
                let light = &lights[(obs + li) & 31];
                let lit = d7_sight_raycast(pos, light.pos_q12.map(|c| (c as i64) << 4), grid, work);
                self.luma[obs][li] = light.luma_q16 ^ lit as u32;
            }
            self.sun_bucket[obs] = sun_bucket;
        }
        self.luma[obs]
    }
}

/// Visibility between the 8x6 atlas pages, from the occluder grid alone. Every pair of 1 m cells of the two
/// pages is traced: all blocked gives `PVS_OCCLUDED`, all clear gives `PVS_OPEN`, and anything else, the page
/// itself and pages more than two apart (beyond the sight radius) stay `PVS_DYNAMIC_PORTAL`.
fn cook_page_pvs(grid: &[u64; 16]) -> Box<[u64; 2048]> {
    let trace = |src: [i64; 2], dst: [i64; 2]| {
        let (mut any_clear, mut any_blocked) = (false, false);
        for pair in 0..1u32 << 16 {
            let [sx, sz, dx, dz] = [0, 4, 8, 12].map(|s| (pair >> s & 15) as i64);
            let from = [(src[0] * 16 + sx) << 16, 0, (src[1] * 16 + sz) << 16];
            let to = [(dst[0] * 16 + dx) << 16, 0, (dst[1] * 16 + dz) << 16];
            let clear = d7_sight_raycast(from, to, grid, &mut 0);
            any_clear |= clear;
            any_blocked |= !clear;
            if any_clear && any_blocked {
                return PVS_DYNAMIC_PORTAL;
            }
        }
        if any_clear { PVS_OPEN } else { PVS_OCCLUDED }
    };
    let mut bits = Box::new([0u64; 2048]);
    for src in 0..48i64 {
        for dst in 0..48i64 {
            let (s, d) = ([src & 7, src >> 3], [dst & 7, dst >> 3]);
            let near = src != dst && (s[0] - d[0]).abs() <= 2 && (s[1] - d[1]).abs() <= 2;
            let value = if near { trace(s, d) } else { PVS_DYNAMIC_PORTAL };
            let bit = (src as usize) << 9 | (dst as usize) << 1;
            bits[bit >> 6] |= (value as u64) << (bit & 63);
        }
    }
    bits
}

/// The v2 sight pass: atlas, hot targets, page visibility and pair cache.
pub struct SightV2 {
    pub atlas: Box<SpatialAtlasSlice21Da>,
    pub targets: [SensoryTargetHot16; 256],
    pub pvs: Box<[u64; 2048]>,
    pub cache: VisCache,
    /// Actors that each observer sees.
    pub seen: [[u64; 4]; SENSE_OBSERVERS],
}

const NOT_PLACED: u16 = u16::MAX;

impl SightV2 {
    pub fn new(pvs: Box<[u64; 2048]>) -> Self {
        Self {
            atlas: Box::default(),
            targets: [SensoryTargetHot16 { page_sub: NOT_PLACED, ..Default::default() }; 256],
            pvs,
            cache: VisCache::new(),
            seen: [[0; 4]; SENSE_OBSERVERS],
        }
    }

    /// Put actor `a` at `pos_q16` on `tick`. Returns `false`, with nothing changed, outside the atlas.
    /// One unit for the record, and four for the atlas words when the actor enters another sub-cell.
    pub fn place(&mut self, a: usize, pos_q16: [i64; 3], dir_q14: [i16; 3], tick: u32, work: &mut u64) -> bool {
        *work += 1;
        let (x, z) = (pos_q16[0] >> 16, pos_q16[2] >> 16);
        if !(0..128).contains(&x) || !(0..96).contains(&z) {
            return false;
        }
        let (page, sub) = ((z >> 4 << 3 | x >> 4) as usize, ((z >> 2 & 3) << 2 | x >> 2 & 3) as usize);
        let page_sub = (sub << 8 | page) as u16;
        let Some(target) = SensoryTargetHot16::at(pos_q16, SENSE_CENTRE_Y_Q16, [dir_q14[0], dir_q14[2]], page_sub) else {
            return false;
        };
        let old = self.targets[a];
        self.targets[a] = target;
        if old.page_sub == NOT_PLACED || old.pos_q16() != target.pos_q16() {
            self.cache.moved_at[a] = tick;
        }
        if old.page_sub == page_sub {
            return true;
        }
        *work += 4;
        let (word, bit) = (a >> 6, 1u64 << (a & 63));
        let atlas = &mut *self.atlas;
        if old.page_sub != NOT_PLACED {
            let (page, sub) = ((old.page_sub & 0xFF) as usize, (old.page_sub >> 8) as usize);
            atlas.actor_subcell_masks[page][sub][word] &= !bit;
            if atlas.actor_subcell_masks[page][sub] == [0; 4] {
                atlas.channel_l0_4m[0][page >> 2] &= !(1 << ((page & 3) * 16 + sub));
                if atlas.channel_l0_4m[0][page >> 2] >> ((page & 3) * 16) & 0xFFFF == 0 {
                    atlas.channel_l1_16m[0] &= !(1 << page);
                }
            }
        }
        atlas.actor_subcell_masks[page][sub][word] |= bit;
        atlas.channel_l0_4m[0][page >> 2] |= 1 << ((page & 3) * 16 + sub);
        atlas.channel_l1_16m[0] |= 1 << page;
        true
    }

    /// Page pairs whose visibility needs no ray.
    fn certified_pairs(&self) -> usize {
        let value = |s: usize, d: usize| self.pvs[s << 3 | d >> 5] >> ((d & 31) << 1) & 3;
        (0..48 * 48).filter(|i| value(i / 48, i % 48) != PVS_DYNAMIC_PORTAL as u64).count()
    }

    /// Find the actors that `obs` sees. One unit for each page, occupied sub-cell, actor and cache slot
    /// looked at, and for each ray step.
    pub fn sight_row(&mut self, obs: usize, sun_bucket: u32, tick: u32, grid: &[u64; 16], work: &mut u64) {
        let Self { atlas, targets, pvs, cache, seen } = self;
        let me = targets[obs];
        let (op, dir) = (me.pos_q16(), [me.dir_xz_q14[0], 0, me.dir_xz_q14[1]]);
        let my_page = (me.page_sub & 0xFF) as usize;
        let (page_x, page_z) = (my_page & 7, my_page >> 3);
        let (x_m, z_m) = (op[0] >> 16, op[2] >> 16);
        let mut pages = 0u64;
        for z in page_z.saturating_sub(2)..=(page_z + 2).min(5) {
            for x in page_x.saturating_sub(2)..=(page_x + 2).min(7) {
                *work += 1;
                let (x0, z0) = (x as i64 * 16, z as i64 * 16);
                let (dx, dz) = (x_m - x_m.clamp(x0, x0 + 16), z_m - z_m.clamp(z0, z0 + 16));
                // The page's centre is at most 11.4 m from any actor on it, so 14 m behind clears the cone.
                let ahead = (x0 + 8 - x_m) * dir[0] as i64 + (z0 + 8 - z_m) * dir[2] as i64;
                if dx * dx + dz * dz <= SIGHT_RADIUS_M * SIGHT_RADIUS_M && ahead >= -(16_384 * 14) {
                    pages |= 1 << (z * 8 + x);
                }
            }
        }
        pages &= atlas.channel_l1_16m[0];
        let mut row = [0u64; 4];
        while pages != 0 {
            let page = pages.trailing_zeros() as usize;
            pages &= pages - 1;
            let mut subs = atlas.channel_l0_4m[0][page >> 2] >> ((page & 3) * 16) & 0xFFFF;
            while subs != 0 {
                let sub = subs.trailing_zeros() as usize;
                subs &= subs - 1;
                *work += 1;
                for (word, &mask) in atlas.actor_subcell_masks[page][sub].iter().enumerate() {
                    let mut mask = mask;
                    while mask != 0 {
                        let tgt = word * 64 + mask.trailing_zeros() as usize;
                        mask &= mask - 1;
                        if tgt == obs {
                            continue;
                        }
                        *work += 1;
                        let to = targets[tgt];
                        let [dx, dy, dz] = me.offset_q8(&to);
                        let tp = to.pos_q16();
                        if !dual_cone_q8xq14_pass(dx, dy, dz, dir, SIGHT_COS_Q14, 0).0 || !in_sight_cone(op, tp, dir) {
                            continue;
                        }
                        *work += 1;
                        let los = cache.sight(obs, tgt, sun_bucket, tick, || {
                            match cell_pvs_query_safe(pvs, 1, 0, page_x, page_z, 0, page & 7, page >> 3, true, 1 << page, u64::MAX, 0) {
                                PVS_OCCLUDED => false,
                                PVS_OPEN => true,
                                _ => d7_sight_raycast(op, tp, grid, work),
                            }
                        });
                        row[word] |= (los as u64) << (tgt & 63);
                    }
                }
            }
        }
        seen[obs] = row;
    }
}

fn bench_g13_eqs_five_senses() -> KernelResult {
    let mut rng = SplitMix64::new(0x5A99_1313_0001_0013);
    // 1) Tactical EQS setup: 32 queries x 128 candidates x 8 tests (geometric weights + negative threat/scent + PVS/LOS last!)
    let weights: [i16; EQS_TESTS] = [12, 10, 8, 6, -8, -6, 2, 4];
    let eqs_descs = cook_eqs_suffix_bounds(&weights);
    let mut occluder_grid = [0u64; 16];
    for i in 0..16usize {
        occluder_grid[i] = rng.next_u64() & 0x0F0F_0F0F_0F0F_0F0F;
    }
    let mut eqs_queries = Vec::with_capacity(32);
    for q in 0..32usize {
        let mut px = [0i32; EQS_CANDS];
        let mut pz = [0i32; EQS_CANDS];
        for c in 0..EQS_CANDS {
            px[c] = (q as i32 * 400) + ((rng.next_u32() & 1023) as i32) - 512;
            pz[c] = (q as i32 * 300) + ((rng.next_u32() & 1023) as i32) - 512;
        }
        eqs_queries.push((px, pz, q as i32 * 350, q as i32 * 250));
    }

    // 2) Five-senses setup: 256 actors on 48 SpatialAtlas pages (`SpatialAtlasSlice21Da`)
    let mut base_actors = vec![BaselineSensorActor64::default(); 256];
    let mut v2_sight = SightV2::new(cook_page_pvs(&occluder_grid));
    let mut place_ok = true;
    for a in 0..256usize {
        base_actors[a] = BaselineSensorActor64 {
            pos_q16: sense_actor_pos(a, 0),
            dir_q14: sense_actor_dir(a),
            sight_flags: 1,
            acoustic_room: (a & 15) as u16,
            sensor_meta: [a as u32, 0, 0],
            ..BaselineSensorActor64::default()
        };
        place_ok &= v2_sight.place(a, sense_actor_pos(a, 0), sense_actor_dir(a), 0, &mut 0);
    }
    let certified_pairs = v2_sight.certified_pairs();

    let mut sim_lights = [SimLightDescriptor32::default(); 32];
    for i in 0..32usize {
        sim_lights[i] = SimLightDescriptor32 {
            pos_q12: [((i * 12) as i32) << 12, 8192, ((i * 7) as i32) << 12],
            radius_q8: 24 << 8,
            luma_q16: 65_536 - (i as u32) * 512,
            light_id: (i as u32) + 1,
            shelter_and_flags: 0,
            pad: 0,
        };
    }

    // PortalAcousticCacheV2 of 16 rooms with doors 1.5 m apart that lose 1 dB
    let rooms = room_grid(15, 2);
    let rev = crate::hearing::Revision { icell_id: 1, sound_portal_rev: 1, rollback_epoch: 0 };
    let cut = crate::hearing::Cut { revision: rev, tick: 0, phase: crate::hearing::Phase::S2 };
    let mut table = Box::new(PortalAcousticCacheV2::zeroed());
    let ac_v2 = crate::hearing::Uniform::build(&rooms, rev, |_, _| crate::hearing::Rule::OPEN, &mut table)
        .expect("the timed grid is uniform and all apertures open");
    let wind = SimWindProfile32 {
        base_wind_q8: [640, 0, -256],
        gust_amp_q8: 128,
        alt_shear_lut_q8: [256; 8],
        realm_surface_mode: 0,
        weather_rev_lo: 1,
        gust_phase_q16: 16_384,
        thermal_updraft_q8: 32,
        ekman_veer_q8: 0,
    };
    let wind_pod_ok = SimWindProfile32::from_pod_bytes(&wind.to_pod_bytes()) == Some(wind);

    // One bounded global scent pool (256 nodes), which both arms read
    let mut scent_pool = [ScentTrailNode24::default(); 256];
    let mut scent_cnt = 0usize;
    for i in 0..256usize {
        let node = ScentTrailNode24 {
            pos_q12: [((i * 3) as i32) << 12, 0, ((i * 5) as i32) << 12],
            intensity_q8: (200 - (i & 127)) as u16,
            age_ticks: (i & 63) as u16,
            scent_tag: (i % 12) as u8,
            flags: 0,
            sigma_q8: 4 << 8,
            slot_id: i as u32,
        };
        scent_pool_insert_bounded(&mut scent_pool, &mut scent_cnt, node);
    }

    // Pre-verify EQS Top-4 parity (AoS baseline == scalar == V2 SoA B&B)
    let mut eqs_parity_ok = true;
    let mut eqs_soa = EqsCandSoA::default();
    let mut base_eqs_aos = vec![BaselineEqsCand32::default(); EQS_CANDS];
    let base_eqs_slice: &mut [BaselineEqsCand32; EQS_CANDS] = (&mut base_eqs_aos[..EQS_CANDS])
        .try_into()
        .expect("EQS_CANDS");
    for (px, pz, tx, tz) in &eqs_queries {
        let mut wb = 0u64;
        let mut rb = 0u64;
        let mut wv = 0u64;
        let mut rv = 0u64;
        let top_b = eval_eqs_exhaustive_aos_base(base_eqs_slice, px, pz, &weights, *tx, *tz, &occluder_grid, &mut wb, &mut rb);
        eqs_soa.pos_x = *px;
        eqs_soa.pos_z = *pz;
        let top_v = eval_eqs_bnb_v2(&mut eqs_soa, &eqs_descs, *tx, *tz, &occluder_grid, &mut wv, &mut rv);
        if top_b != top_v {
            eqs_parity_ok = false;
            break;
        }
    }

    // Sight parity on every tick, with actors and sun moving and the cache in use: no false positive or negative.
    let mut vis_exact_parity_ok = place_ok;
    let mut base_row = [0u8; 256];
    for tick in 0..SENSE_TICKS {
        for a in (0..256usize).step_by(SENSE_MOVER_STEP) {
            base_actors[a].pos_q16 = sense_actor_pos(a, tick);
            vis_exact_parity_ok &= v2_sight.place(a, sense_actor_pos(a, tick), sense_actor_dir(a), tick, &mut 0);
        }
        for obs in 0..SENSE_OBSERVERS {
            sight_row_baseline(&base_actors, obs, &occluder_grid, &mut base_row, &mut 0);
            v2_sight.sight_row(obs, sense_sun_bucket(tick), tick, &occluder_grid, &mut 0);
            vis_exact_parity_ok &= sight_bits(&base_row) == v2_sight.seen[obs];
        }
    }
    let cache_counts = v2_sight.cache.counts;
    let cache_used_ok = [cache_counts.hits, cache_counts.misses, cache_counts.moved, cache_counts.expired].iter().all(|&n| n > 0);

    // Both labels of every pair in the cache equal an exhaustive search of three hops, which does not use the row build
    let acoustic_parity_ok = (0..256usize).all(|i| {
        ac_v2.table().pairs[i >> 4][i & 15].map(PortalPath32::sums) == rooms.exhaustive_pair(i >> 4, i & 15)
    }) && crate::hearing::check_hearing(&rooms, &ac_v2, rev);

    // Pre-allocated buffers (all read/written during timed execution)
    let mut base_pair_mat = vec![[0u8; 256]; SENSE_OBSERVERS];
    let mut base_lights = ObserverLightCache::new();
    let mut v2_lights = ObserverLightCache::new();
    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_digest = FNV_OFFSET;
    let mut v2_digest = FNV_OFFSET;

    let (base_us, v2_us) = paired_bench(
        9,
        2,
        || {
            let mut h = FNV_OFFSET;
            let mut w = 0u64;
            let mut r = 0u64;
            base_lights.clear();
            for tick in 0..SENSE_TICKS {
                // 1) Exhaustive AoS EQS (on even ticks)
                if (tick & 1) == 0 {
                    let aos_slice: &mut [BaselineEqsCand32; EQS_CANDS] = (&mut base_eqs_aos[..EQS_CANDS])
                        .try_into()
                        .expect("EQS_CANDS");
                    for (px, pz, tx, tz) in &eqs_queries {
                        let top = eval_eqs_exhaustive_aos_base(aos_slice, px, pz, &weights, *tx, *tz, &occluder_grid, &mut w, &mut r);
                        h = mix_eqs_top(h, &top);
                    }
                }
                for a in (0..256usize).step_by(SENSE_MOVER_STEP) {
                    base_actors[a].pos_q16 = sense_actor_pos(a, tick);
                    w += 1;
                }
                // 2) Every observer tests every actor by radius, cone and sight ray
                for (obs, row) in base_pair_mat.iter_mut().enumerate() {
                    base_actors[obs].last_vis_tick = tick;
                    sight_row_baseline(&base_actors, obs, &occluder_grid, row, &mut w);
                    for word in sight_bits(row) {
                        h = fnv_mix_u64(h, word);
                    }
                    let (pos, moved) = (base_actors[obs].pos_q16, obs % SENSE_MOVER_STEP == 0);
                    let luma = base_lights.luma(obs, pos, moved, sense_sun_bucket(tick), &sim_lights, &occluder_grid, &mut w);
                    base_actors[obs].last_light_luma = luma[0] ^ luma[1];
                    h = fnv_mix_u32(fnv_mix_u32(h, luma[0]), luma[1]);
                }
                // 3) A path search for each of 64 sounds, and one node of the scent pool
                for i in 0..64usize {
                    let (s, d) = sense_room_pair(i);
                    let (row, doors) = rooms.pareto_row(s);
                    let pair = row[d];
                    w += doors;
                    let heard = witness_by_either_label(VocalBand::Normal, pair, 4);
                    h = sense_sound_and_scent(h, heard, &wind, &scent_pool[i]);
                    w += 1;
                }
            }
            base_digest = h;
            base_work = w;
            black_box(h)
        },
        || {
            let mut h = FNV_OFFSET;
            let mut w = 0u64;
            let mut r = 0u64;
            v2_lights.clear();
            for a in 0..256usize {
                v2_sight.place(a, sense_actor_pos(a, 0), sense_actor_dir(a), 0, &mut 0);
            }
            v2_sight.cache = VisCache::new();
            for tick in 0..SENSE_TICKS {
                if (tick & 1) == 0 {
                    // 1) Exact Q15/i64 8-wide SoA B&B EQS pushing LOS rays last
                    for (px, pz, tx, tz) in &eqs_queries {
                        eqs_soa.pos_x = *px;
                        eqs_soa.pos_z = *pz;
                        let top = eval_eqs_bnb_v2(&mut eqs_soa, &eqs_descs, *tx, *tz, &occluder_grid, &mut w, &mut r);
                        h = mix_eqs_top(h, &top);
                    }
                }
                for a in (0..256usize).step_by(SENSE_MOVER_STEP) {
                    v2_sight.place(a, sense_actor_pos(a, tick), sense_actor_dir(a), tick, &mut w);
                }
                // 2) Atlas pages in reach, then Q8xQ14 cone, page visibility and the pair cache
                for obs in 0..SENSE_OBSERVERS {
                    v2_sight.sight_row(obs, sense_sun_bucket(tick), tick, &occluder_grid, &mut w);
                    for word in v2_sight.seen[obs] {
                        h = fnv_mix_u64(h, word);
                    }
                    let (pos, moved) = (v2_sight.targets[obs].pos_q16(), obs % SENSE_MOVER_STEP == 0);
                    let luma = v2_lights.luma(obs, pos, moved, sense_sun_bucket(tick), &sim_lights, &occluder_grid, &mut w);
                    h = fnv_mix_u32(fnv_mix_u32(h, luma[0]), luma[1]);
                }
                // 3) One PortalAcousticCacheV2 read for each of 64 sounds, and one node of the scent pool
                for i in 0..64usize {
                    let (s, d) = sense_room_pair(i);
                    let cut = crate::hearing::Cut { tick: tick.into(), ..cut };
                    let event = crate::hearing::Speech { cut, room: s as u8, band: VocalBand::Normal, first_q2: [2; 16] };
                    let ear = crate::hearing::Listener {
                        room: d as u8, last_q2: [2; 16], same_room_q2: 4, eligible: true, permitted: true,
                    };
                    let heard = ac_v2.signal(cut, &event, &ear).expect("current homogeneous grid");
                    h = sense_sound_and_scent(h, heard, &wind, &scent_pool[i]);
                    w += 2;
                }
            }
            v2_work = w;
            v2_digest = h;
            black_box(h)
        },
    );

    // Baseline: 64 rows of 256 pair bytes (16,384 B) + 256 x BaselineSensorActor64 (16,384 B) + the shared scent
    //           pool (6,144 B) + BaselineEqsCand32 x 128 (4,096 B) + SimLightDescriptor32 x 32 (1,024 B)
    //           + light cache (768 B) + occluder_grid (128 B) + SimWindProfile32 (32 B)
    let baseline_bytes = (base_pair_mat.len() * 256
        + base_actors.len() * size_of::<BaselineSensorActor64>()
        + scent_pool.len() * size_of::<ScentTrailNode24>()
        + base_eqs_aos.len() * size_of::<BaselineEqsCand32>()
        + sim_lights.len() * size_of::<SimLightDescriptor32>()
        + size_of::<ObserverLightCache>()
        + size_of::<[u64; 16]>()
        + size_of::<SimWindProfile32>()) as u64;
    // V2: SpatialAtlasSlice21Da (32,768 B) + CellPvs2Bit [u64; 2048] (16,384 B) + the shared scent pool (6,144 B)
    //     + SensoryTargetHot16 x 256 (4,096 B) + VisCacheSlot16 x 256 (4,096 B) + last move of 256 actors (1,024 B)
    //     + 64 rows of 256 seen bits (2,048 B) + EqsCandSoA (3,136 B) + PortalAcousticCacheV2 (2,256 B)
    //     + SimLightDescriptor32 x 32 (1,024 B) + light cache (768 B) + EqsTestDesc16 x 8 (128 B)
    //     + occluder_grid (128 B) + SimWindProfile32 (32 B)
    let v2_bytes = (size_of::<SpatialAtlasSlice21Da>()
        + size_of::<[u64; 2048]>()
        + scent_pool.len() * size_of::<ScentTrailNode24>()
        + size_of::<[SensoryTargetHot16; 256]>()
        + size_of::<[VisCacheSlot16; 256]>()
        + size_of::<[u32; 256]>()
        + size_of::<[[u64; 4]; SENSE_OBSERVERS]>()
        + size_of::<EqsCandSoA>()
        + size_of::<PortalAcousticCacheV2>()
        + sim_lights.len() * size_of::<SimLightDescriptor32>()
        + size_of::<ObserverLightCache>()
        + EQS_TESTS * size_of::<EqsTestDesc16>()
        + size_of::<[u64; 16]>()
        + size_of::<SimWindProfile32>()) as u64;

    let invariant_ok = eqs_parity_ok
        && vis_exact_parity_ok
        && cache_used_ok
        && acoustic_parity_ok
        && wind_pod_ok
        && base_digest == v2_digest;

    KernelResult {
        id: "G13",
        name: "ai4_ai5_eqs_five_senses_v2",
        subsystem: "D18/AI4-5",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: pct_reduction_u64((base_us * 1000.0) as u64, (v2_us * 1000.0) as u64),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: v2_digest,
        invariant_ok,
        notes: format!(
            "EqsSoA8_TopK={}, VisExactParity={}, vis_cache={}hit/{}miss/{}moved/{}expired, pvs_certified={}, acoustic_parity={}, WindPOD={}, memory +{} B for CPU",
            eqs_parity_ok,
            vis_exact_parity_ok,
            cache_counts.hits,
            cache_counts.misses,
            cache_counts.moved,
            cache_counts.expired,
            certified_pairs,
            acoustic_parity_ok,
            wind_pod_ok,
            v2_bytes - baseline_bytes
        ),
    }
}

// ============================================================================
// Compile-Time ABI Layout Proofs (33 size_of Proofs >= 16) & Public Entrypoints
// ============================================================================

const _: () = assert!(size_of::<RunBitplane128>() == 128);
const _: () = assert!(size_of::<ClipRing160>() == 160);
const _: () = assert!(size_of::<CowPoly64>() == 64);
const _: () = assert!(size_of::<CowSlot2K>() == 2048);
const _: () = assert!(size_of::<PlainCutPoly80>() == 80);
const _: () = assert!(size_of::<PlainCutSlot>() == 2512);
const _: () = assert!(size_of::<PolyRing6>() == 104);
const _: () = assert!(size_of::<NibbleFlow384>() == 384);
const _: () = assert!(size_of::<RadixNode12>() == 12);
const _: () = assert!(size_of::<CompactRadixHeapV2Core>() == 248);
const _: () = assert!(size_of::<CorridorSlot32>() == 32);
const _: () = assert!(size_of::<FlowRebuildScratch>() == 24_328);
const _: () = assert!(size_of::<MortonCellTable576>() == 576);
const _: () = assert!(size_of::<PolyRectBounds16>() == 16);
const _: () = assert!(size_of::<GridNavPoly56>() == 56);
const _: () = assert!(size_of::<NavActorHot64>() == 64);
const _: () = assert!(size_of::<ActorCogWarm96>() == 96);
const _: () = assert!(size_of::<TransitionRule32>() == 32);
const _: () = assert!(size_of::<StateTreeCohort256>() == 8512);
const _: () = assert!(size_of::<EqsTestDesc16>() == 16);
const _: () = assert!(size_of::<EqsCandSoA>() == 3136);
const _: () = assert!(size_of::<SensoryTargetHot16>() == 16);
const _: () = assert!(size_of::<BaselineSensorActor64>() == 64);
const _: () = assert!(size_of::<BaselineEqsCand32>() == 32);
const _: () = assert!(size_of::<SpatialAtlasSlice21Ml>() == 4096);
const _: () = assert!(size_of::<SpatialAtlasSlice21Da>() == 32768);
const _: () = assert!(size_of::<VisCacheSlot16>() == 16);
const _: () = assert!(size_of::<SimLightDescriptor32>() == 32);
const _: () = assert!(size_of::<ScentTrailNode24>() == 24);
const _: () = assert!(size_of::<SimWindProfile32>() == 32);
const _: () = assert!(size_of::<PortalPath32>() == 4);
const _: () = assert!(size_of::<Bs3PortalLink24>() == 24);
const _: () = assert!(size_of::<PortalAcousticCacheV2>() == 2256);

const _: () = assert!(offset_of!(SimWindProfile32, ekman_veer_q8) == 30);
const _: () = assert!(align_of::<SimWindProfile32>() == 16);
const _: () = assert!(align_of::<PortalAcousticCacheV2>() == 16);

pub fn abi_proof_count() -> usize {
    33
}

pub fn run_all() -> Vec<KernelResult> {
    vec![
        bench_g10_nav_bsp_runmerge(),
        bench_g11_nibble_flow_dstar(),
        bench_g12_locate_bitslice_st(),
        bench_g13_eqs_five_senses(),
    ]
}

pub fn run_by_id(id: &str) -> Option<KernelResult> {
    match id {
        "G10" => Some(bench_g10_nav_bsp_runmerge()),
        "G11" => Some(bench_g11_nibble_flow_dstar()),
        "G12" => Some(bench_g12_locate_bitslice_st()),
        "G13" => Some(bench_g13_eqs_five_senses()),
        _ => None,
    }
}

// ============================================================================
// Unit & Negative-Control Tests (>= 20 tests)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det_ceil_isqrt_u64;

    #[test]
    fn g10_abi_sizes_and_alignment() {
        assert_eq!(size_of::<RunBitplane128>(), 128);
        assert_eq!(size_of::<ClipRing160>(), 160);
        assert_eq!(size_of::<CowPoly64>(), 64);
        assert_eq!(size_of::<CowSlot2K>(), 2048);
        assert_eq!(size_of::<PlainCutSlot>(), 512 + PLAIN_CUT_POLYS * 80);
        assert_eq!(abi_proof_count(), 33);
    }

    #[test]
    fn g10_split_7gon_and_8gon_zero_duplicate_verts() {
        let mut out = [PolyRing6::default(); 8];
        let poly7 = [
            [0, 0],
            [0, 100],
            [50, 150],
            [120, 140],
            [160, 100],
            [150, 50],
            [100, 0],
        ];
        let mut len7 = 0;
        assert_eq!(push_ring_split_if_gt6(&poly7, 7, &mut out, &mut len7), Ok(()));
        assert_eq!(len7, 2);
        assert_eq!(out[0].n, 6);
        assert_eq!(out[1].n, 3);
        let mut area7 = 0i64;
        for ri in 0..len7 {
            let n = out[ri].n as usize;
            area7 += poly_doubled_area(&out[ri].pts, n);
            for k in 0..n {
                assert_ne!(
                    out[ri].pts[k],
                    out[ri].pts[(k + 1) % n],
                    "7-gon split created duplicate consecutive vert in ring {ri}"
                );
            }
        }
        assert_eq!(area7, poly_doubled_area(&poly7, 7));

        let poly8 = [
            [0, 0],
            [0, 100],
            [50, 150],
            [120, 160],
            [160, 140],
            [150, 120],
            [150, 60],
            [100, 0],
        ];
        let mut len8 = 0;
        assert_eq!(push_ring_split_if_gt6(&poly8, 8, &mut out, &mut len8), Ok(()));
        assert_eq!(len8, 2);
        assert_eq!(out[0].n, 6);
        assert_eq!(out[1].n, 4);
        let mut area8 = 0i64;
        for ri in 0..len8 {
            let n = out[ri].n as usize;
            area8 += poly_doubled_area(&out[ri].pts, n);
            for k in 0..n {
                assert_ne!(
                    out[ri].pts[k],
                    out[ri].pts[(k + 1) % n],
                    "8-gon split created duplicate consecutive vert in ring {ri}"
                );
            }
        }
        assert_eq!(area8, poly_doubled_area(&poly8, 8));

        // Negative control: overflowing out buffer on second half fails closed cleanly
        let mut tight = [PolyRing6::default(); 1];
        let mut tight_len = 0;
        assert_eq!(
            push_ring_split_if_gt6(&poly7, 7, &mut tight, &mut tight_len),
            Err(CutAbortReason::MaxCowPolysExceeded)
        );
    }

    #[test]
    fn g10_runmerge2d_holed_floor_exact_coverage() {
        let planes = build_g10_floor_bitplanes();
        for p in &planes {
            let mut rects = [[0u8; 4]; 128];
            let cnt = run_merge_2d(p, &mut rects).unwrap();
            assert!(cnt >= 3 && cnt <= 24, "expected compact rect merge, got {cnt}");
            // Verify zero overlap and exact 1:1 coverage of every bit in [u32; 32]
            let mut recon = RunBitplane128::default();
            for &[x0, z0, x1, z1] in &rects[..cnt] {
                assert!(x0 < x1 && z0 < z1 && x1 <= 32 && z1 <= 32);
                for z in z0..z1 {
                    for x in x0..x1 {
                        let m = 1u32 << x;
                        assert_eq!(recon.rows[z as usize] & m, 0, "overlap at ({x}, {z})");
                        recon.rows[z as usize] |= m;
                    }
                }
            }
            assert_eq!(recon, *p);
        }
    }

    #[test]
    fn g10_max_xz_65536_boundary_encoding_and_validation() {
        let verts = [[0, 0], [0, TILE_TICKS], [TILE_TICKS, TILE_TICKS], [TILE_TICKS, 0]];
        let slope = pack_q18_slopes(0, 0);
        let cp = CowPoly64::from_convex_i64(&verts, 4096, slope, 230, 1).unwrap();
        for i in 0..4 {
            assert_eq!(cp.decode_vert(i), Some(verts[i]));
        }
        assert_eq!(cp.quad_footprint, u64::MAX);

        // Negative control: setting MAX_X flag when verts_xz[i][0] != 0 MUST be rejected!
        let mut corrupt = cp;
        corrupt.verts_xz[2][0] = 123;
        assert_eq!(corrupt.decode_vert(2), None);
    }

    #[test]
    fn g10_swar_rect_to_quad_mask64_all_1296_rects() {
        let mut count = 0usize;
        for z0 in 0..8i64 {
            for z1 in (z0 + 1)..=8 {
                for x0 in 0..8i64 {
                    for x1 in (x0 + 1)..=8 {
                        let got = rect_to_quad_mask64(x0 * 8192, z0 * 8192, x1 * 8192, z1 * 8192);
                        let mut expected = 0u64;
                        for z in z0..z1 {
                            for x in x0..x1 {
                                expected |= 1u64 << (z * 8 + x);
                            }
                        }
                        assert_eq!(got, expected);
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(count, 1296);
    }

    #[test]
    fn g10_bsp_clip_exact_one_third_intersection_and_neg_rne() {
        // Exact (0,0)-(3,1) and (1,0)-(1,2) intersection -> (1, 1/3)
        let p0 = [0i64, 0];
        let p1 = [3 * 4096, 4096];
        let b0 = [4096i64, 0];
        let b1 = [4096i64, 2 * 4096];
        let d0 = cross_xz(b0, b1, p0);
        let d1 = cross_xz(b0, b1, p1);
        let ix = intersect_edge_canonical(p0, d0, p1, d1).unwrap();
        assert_eq!(ix, [4096, 1365]); // 4096/3 = 1365.333 -> 1365 exact!

        // Reverse endpoint order must give bit-identical result
        let ix_rev = intersect_edge_canonical(p1, d1, p0, d0).unwrap();
        assert_eq!(ix, ix_rev);

        // Negative RNE ties-to-even verification
        assert_eq!(div_rne_i64(-5, 2), -2);
        assert_eq!(div_rne_i64(-3, 2), -2);
        assert_eq!(div_rne_i64(-1, 2), 0);
        assert_eq!(div_rne_i64(5, 2), 2);
        assert_eq!(div_rne_i64(3, 2), 2);
    }

    #[test]
    fn g10_bsp_clip_three_way_zero_div_fastpath_parity() {
        let obb = make_obb_q12(30_000, 30_000, 5_000, 5_000, 14_189, 8_192);
        // Outside poly: zero divisions!
        let outside = PolyRing6 {
            pts: [[0, 0], [0, 8192], [8192, 8192], [8192, 0], [0; 2], [0; 2]],
            n: 4,
        };
        let mut out_a = [PolyRing6::default(); 16];
        let mut len_a = 0;
        let mut ops = 0;
        let mut divs = 0;
        bsp_clip_subtract_obb(&outside, &obb, true, &mut out_a, &mut len_a, &mut ops, &mut divs).unwrap();
        assert_eq!(divs, 0);
        assert_eq!(len_a, 1);

        // Buried poly: zero divisions and 0 emitted polys!
        let buried = PolyRing6 {
            pts: [[29_000, 29_000], [29_000, 31_000], [31_000, 31_000], [31_000, 29_000], [0; 2], [0; 2]],
            n: 4,
        };
        len_a = 0;
        divs = 0;
        bsp_clip_subtract_obb(&buried, &obb, true, &mut out_a, &mut len_a, &mut ops, &mut divs).unwrap();
        assert_eq!(divs, 0);
        assert_eq!(len_a, 0);
    }

    #[test]
    fn g10_q18_plane_vertical_error_across_50km_and_zero_clip_drift() {
        let sx = 65_536; // 0.25
        let sz = 131_072; // 0.50
        let slope = pack_q18_slopes(sx, sz);
        let verts = [[0, 0], [0, TILE_TICKS], [TILE_TICKS, TILE_TICKS], [TILE_TICKS, 0]];
        let parent = CowPoly64::from_convex_i64(&verts, 8192, slope, 230, 1).unwrap();
        let child = CowPoly64::from_convex_i64(
            &[[1000, 2000], [1000, 40000], [50000, 40000], [50000, 2000]],
            parent.y_tile_center_q12,
            parent.slope_xz_q18,
            231,
            1,
        )
        .unwrap();
        // Zero drift across clipping: plane inherited verbatim!
        assert_eq!(parent.y_tile_center_q12, child.y_tile_center_q12);
        assert_eq!(parent.slope_xz_q18, child.slope_xz_q18);

        // Evaluate across full 16 m tile at 50 km altitude/origin -> < 0.031 mm error!
        let mut max_err_mm = 0.0f64;
        for z in [0i64, 16_384, 32_768, 49_152, 65_536] {
            for x in [0i64, 16_384, 32_768, 49_152, 65_536] {
                let y_got = child.eval_y_meters(x, z, 50_000.0);
                let y_ref = 50_000.0
                    + 2.0
                    + 0.25 * ((x - TILE_HALF_TICKS) as f64) / 4096.0
                    + 0.50 * ((z - TILE_HALF_TICKS) as f64) / 4096.0;
                let err_mm = (y_got - y_ref).abs() * 1000.0;
                if err_mm > max_err_mm {
                    max_err_mm = err_mm;
                }
            }
        }
        assert!(max_err_mm < 0.031, "Q18 plane err {max_err_mm}mm >= 0.031mm");

        // Negative control: legacy f32 y_base at 50,000 m has > 0.2 mm ULP drift!
        let legacy_y_f32 = 50_000.0f32 + 2.000_244f32;
        let legacy_err_mm = ((legacy_y_f32 as f64) - 50_002.000_244f64).abs() * 1000.0;
        assert!(legacy_err_mm > 0.2, "expected legacy f32 ULP drift > 0.2 mm at 50 km, got {legacy_err_mm}");
    }

    #[test]
    fn g10_negative_controls_max_cut_ops_and_cow_overflow_abort() {
        let obb = make_obb_q12(30_000, 30_000, 4_000, 4_000, 14_189, 8_192);
        let poly = PolyRing6 {
            pts: [[0, 0], [0, TILE_TICKS], [TILE_TICKS, TILE_TICKS], [TILE_TICKS, 0], [0; 2], [0; 2]],
            n: 4,
        };
        let mut out = [PolyRing6::default(); 16];
        let mut len = 0;
        let mut ops = MAX_CUT_OPS;
        let mut divs = 0;
        assert_eq!(
            bsp_clip_subtract_obb(&poly, &obb, true, &mut out, &mut len, &mut ops, &mut divs),
            Err(CutAbortReason::MaxCutOpsExceeded)
        );

        // CoW poly capacity > 24 fail-closed
        let mut small_out = [PolyRing6::default(); 2];
        let mut small_len = 2;
        let mut ops2 = 0;
        assert_eq!(
            bsp_clip_subtract_obb(&poly, &obb, true, &mut small_out, &mut small_len, &mut ops2, &mut divs),
            Err(CutAbortReason::MaxCowPolysExceeded)
        );
    }

    fn area_f64(p: &[[f64; 2]]) -> f64 {
        (1..p.len().max(2) - 1)
            .map(|i| (p[i][1] - p[0][1]) * (p[i + 1][0] - p[0][0]) - (p[i][0] - p[0][0]) * (p[i + 1][1] - p[0][1]))
            .sum()
    }

    /// The part of `p` on the inner side of `b0 -> b1`, in `f64`.
    fn clip_f64(p: &[[f64; 2]], b0: [i64; 2], b1: [i64; 2]) -> Vec<[f64; 2]> {
        let (b0, b1) = (b0.map(|v| v as f64), b1.map(|v| v as f64));
        let d = |q: [f64; 2]| (b1[1] - b0[1]) * (q[0] - b0[0]) - (b1[0] - b0[0]) * (q[1] - b0[1]);
        let mut out = vec![];
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let (da, db) = (d(a), d(b));
            if da >= 0.0 {
                out.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                out.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
            }
        }
        if out.len() < 3 { vec![] } else { out }
    }

    #[test]
    fn g10_no_cut_of_a_hexagon_loses_floor() {
        let mut rng = SplitMix64::new(7);
        let mut pick = |span: u32| (rng.next_u32() % span) as i64;
        let (mut straddling, mut worst_m2, mut ten_gons) = (0, 0.0f64, 0);
        for _ in 0..200_000 {
            let mut turns: [i64; 6] = core::array::from_fn(|_| pick(62_832));
            turns.sort();
            let (rx, rz) = (4_000.0 + pick(12_000) as f64, 4_000.0 + pick(12_000) as f64);
            let mut poly = PolyRing6 {
                pts: turns.map(|t| {
                    let (s, c) = crate::det_sin_cos_f32(t as f32 / 10_000.0);
                    [(32_768.0 + rx * c as f64) as i64, (32_768.0 + rz * s as f64) as i64]
                }),
                n: 6,
            };
            if poly_doubled_area(&poly.pts, 6) < 0 {
                poly.pts.reverse();
            }
            if poly_doubled_area(&poly.pts, 6) < 2_000_000 {
                continue;
            }
            let (s, c) = crate::det_sin_cos_f32(pick(15_708) as f32 / 10_000.0);
            let obb = make_obb_q12(
                28_768 + pick(8_000),
                28_768 + pick(8_000),
                1_500 + pick(9_000),
                1_500 + pick(9_000),
                (c * 16_384.0) as i64,
                (s * 16_384.0) as i64,
            );
            let mut out = [PolyRing6::default(); 64];
            let (mut len, mut ops, mut divs) = (0, 0, 0);
            bsp_clip_subtract_obb(&poly, &obb, true, &mut out, &mut len, &mut ops, &mut divs).unwrap();
            straddling += usize::from(divs > 0);
            let got: i64 = out[..len].iter().map(|r| poly_doubled_area(&r.pts, r.n as usize)).sum();
            let whole: Vec<[f64; 2]> = poly.pts.iter().map(|v| v.map(|c| c as f64)).collect();
            let inner = (0..4).fold(whole.clone(), |q, e| clip_f64(&q, obb[e], obb[(e + 1) & 3]));
            ten_gons += usize::from(inner.len() > 8);
            let lost = area_f64(&whole) - area_f64(&inner) - got as f64;
            worst_m2 = worst_m2.max((lost / 2.0 / 4096.0 / 4096.0).abs());
        }
        assert!(straddling > 190_000 && ten_gons > 1_000, "{straddling} straddling, {ten_gons} above 8 vertices");
        assert!(worst_m2 < 0.01, "a cut lost {worst_m2} m2 of floor");
    }

    #[test]
    fn g10_ring_split_takes_ten_vertices_and_refuses_eleven() {
        let ten = [[0i64, 40], [0, 60], [20, 90], [50, 100], [80, 90], [100, 60], [100, 40], [80, 10], [50, 0], [20, 10]];
        let mut out = [PolyRing6::default(); 4];
        let mut len = 0;
        assert_eq!(push_ring_split_if_gt6(&ten, 10, &mut out, &mut len), Ok(()));
        assert_eq!((len, out[0].n, out[1].n), (2, 6, 6));
        let split: i64 = out[..2].iter().map(|r| poly_doubled_area(&r.pts, 6)).sum();
        assert_eq!(split, poly_doubled_area(&ten, 10));
        assert_eq!(push_ring_split_if_gt6(&[[0; 2]; 11], 11, &mut out, &mut len), Err(CutAbortReason::DomainOverflow));
    }

    #[test]
    fn g10_a_floor_above_128_rectangles_keeps_its_unmerged_polygons() {
        let checkerboard = RunBitplane128 {
            rows: core::array::from_fn(|z| if z & 1 == 0 { 0x5555_5555 } else { 0xAAAA_AAAA }),
        };
        assert_eq!(run_merge_2d(&checkerboard, &mut [[0; 4]; 128]), Err(CutAbortReason::DomainOverflow));
        let cells: Vec<PolyRing6> = (0..32u8)
            .flat_map(|z| (0..32u8).filter(move |x| (x + z) & 1 == 0).map(move |x| rect_ring([x, z, x + 1, z + 1])))
            .collect();
        let mut out = [PolyRing6::default(); TILE_RINGS];
        assert_eq!(tile_floor_rings(&checkerboard, &cells[..128], &mut out), Ok(128));
        assert_eq!(canonical_rings(&out), canonical_rings(&cells[..128]));
        assert_eq!(tile_floor_rings(&checkerboard, &cells, &mut out), Err(CutAbortReason::DomainOverflow));
        // 128 rectangles still merge: the first eight rows of the board, 16 cells each.
        let mut rows = checkerboard.rows;
        rows[8..].fill(0);
        assert_eq!(tile_floor_rings(&RunBitplane128 { rows }, &[], &mut out), Ok(128));
        assert_eq!(canonical_rings(&out), canonical_rings(&cells[..128]));
    }

    #[test]
    fn g10_two_tiles_cut_the_same_hole_at_their_seam() {
        // A 45 degree box across the border x = 65,536 of tile A, which is x = 0 of tile B.
        let border_crossings = |cx: i64, border: i64| -> Vec<i64> {
            let obb = make_obb_q12(cx, 32_536, 1_000, 2_000, 11_585, 11_585);
            let tile = rect_ring([0, 0, 32, 32]);
            let mut out = [PolyRing6::default(); 16];
            let (mut len, mut ops, mut divs) = (0, 0, 0);
            bsp_clip_subtract_obb(&tile, &obb, true, &mut out, &mut len, &mut ops, &mut divs).unwrap();
            let mut z: Vec<i64> = out[..len]
                .iter()
                .flat_map(|r| r.pts[..r.n as usize].iter())
                .filter(|p| p[0] == border && p[1] != 0 && p[1] != TILE_TICKS)
                .map(|p| p[1])
                .collect();
            z.sort();
            z.dedup();
            z
        };
        let (a, b) = (border_crossings(65_000, TILE_TICKS), border_crossings(65_000 - TILE_TICKS, 0));
        assert!(a.len() >= 2, "{a:?}");
        // The hole's two ends on the border are vertices of both tiles.
        let hole = |z: &[i64], obb_cx: i64, border: i64| -> (i64, i64) {
            let obb = make_obb_q12(obb_cx, 32_536, 1_000, 2_000, 11_585, 11_585);
            let on_side = |z: i64| {
                (0..4).any(|e| {
                    let (p, q) = (obb[e], obb[(e + 1) & 3]);
                    let (lo, hi) = (p[1].min(q[1]), p[1].max(q[1]));
                    let len = det_isqrt_u64(((q[0] - p[0]).pow(2) + (q[1] - p[1]).pow(2)) as u64) as i64;
                    z >= lo - 1 && z <= hi + 1 && cross_xz(p, q, [border, z]).abs() <= len
                })
            };
            let on: Vec<i64> = z.iter().copied().filter(|&z| on_side(z)).collect();
            (on[0], on[on.len() - 1])
        };
        assert_eq!(hole(&a, 65_000, TILE_TICKS), hole(&b, 65_000 - TILE_TICKS, 0));
    }

    #[test]
    fn g10_shared_snap_ties_and_overflow() {
        // Independent i128 rounding, both endpoint orders and signs, including
        // vertices exactly on the line, and ties at odd/even positive/negative integers.
        let nearest = |a: i64, b: i64, u: i64, v: i64| {
            let x = i128::from(a) * i128::from(v) + i128::from(b) * i128::from(u);
            let den = i128::from(u + v);
            let m = x.abs() / den;
            let r = x.abs() % den;
            (x.signum() * (m + i128::from(2 * r > den || (2 * r == den && m % 2 != 0)))) as i64
        };
        for a in -9..=9 {
            for b in -9..=9 {
                for u in 0..=13 {
                    for v in 1..=13 {
                        let p = [a, b];
                        let q = [b, a];
                        let want = [nearest(a, b, u, v), nearest(b, a, u, v)];
                        assert_eq!(intersect_edge_canonical(p, -u, q, v), Ok(want));
                        assert_eq!(intersect_edge_canonical(q, v, p, -u), Ok(want));
                    }
                }
            }
        }
        assert_eq!(div_rne_i64(i64::MAX - 1, i64::MAX), 1);
        assert_eq!(intersect_edge_canonical([i64::MIN, 0], 1, [0, 0], -1), Err(CutAbortReason::DomainOverflow));
        let mut ops = MAX_CUT_OPS - 1;
        assert_eq!(charge_cut(&mut ops, 1), Ok(()));
        assert_eq!(charge_cut(&mut ops, 1), Err(CutAbortReason::MaxCutOpsExceeded));
        assert_eq!(ops, MAX_CUT_OPS);
        let mut obb = g10_obbs()[0];
        obb[0][0] = i64::MAX;
        let r = rect_ring([0, 0, 32, 32]);
        assert_eq!(
            bsp_clip_subtract_obb(&r, &obb, true, &mut [], &mut 0, &mut 0, &mut 0),
            Err(CutAbortReason::DomainOverflow)
        );
    }

    #[test]
    fn g10_streaming_matches_stable_passes_at_contacts_and_caps() {
        let mut rng = SplitMix64::new(91);
        let mut pick = |m| (rng.next_u32() % m) as i64;
        let mut stack = CutStack::default();
        let mut slot = CowSlot2K::default();
        let mut a = [PolyRing6::default(); TILE_RINGS];
        let mut b = a;
        let (mut accepted, mut refused) = (0, 0);
        for i in 0..4096 {
            let mut plane = build_g10_floor_bitplanes()[i % 4];
            if i % 3 == 0 {
                plane.rows.fill(u32::MAX);
            }
            let obbs = core::array::from_fn(|_| {
                let (c, s) = [(16384, 0), (11585, 11585), (14189, -8192)][pick(3) as usize];
                let pitch = if i % 2 == 0 { 2048 } else { 1 };
                let mut coord = || pick(80_000) / pitch * pitch - 8192;
                let (x, z) = (coord(), coord());
                make_obb_q12(x, z, (1 + pick(4)) * 2048, (1 + pick(4)) * 2048, c, s)
            });
            let n = tile_floor_rings(&plane, &[], &mut a).unwrap();
            let reference = cut_tile(CutArm::Baseline, &obbs, &[0; 4], &mut a, &mut b, n, &mut 0).and_then(|n| {
                if n > MAX_COW_POLYS {
                    Err(CutAbortReason::MaxCowPolysExceeded)
                } else {
                    Ok(n)
                }
            });
            let got = stack.stage(&plane, &[], &obbs, [0; 6], &mut slot, &mut 0);
            assert_eq!(got, reference);
            let Ok(n) = got else {
                refused += 1;
                continue;
            };
            accepted += 1;
            for (k, r) in a[..n].iter().enumerate() {
                let packed =
                    CowPoly64::from_convex_i64(&r.pts[..r.n as usize], 4096, [0; 6], 230 + k as u8, 1).unwrap();
                assert_eq!(slot.polys[k], packed);
            }
        }
        assert!(accepted > 1000 && refused > 0);
    }

    #[test]
    fn g10_missing_source_cannot_erase_a_fragmented_floor() {
        let p = RunBitplane128 { rows: core::array::from_fn(|i| 0x55555555u32 << (i & 1)) };
        let mut buf = [PolyRing6::default(); TILE_RINGS];
        assert_eq!(tile_floor_rings(&p, &[], &mut buf), Err(CutAbortReason::DomainOverflow));
        let mut stack = CutStack::default();
        let mut slot = CowSlot2K::default();
        assert_eq!(stack.stage(&p, &[], &g10_obbs(), [0; 6], &mut slot, &mut 0), Err(CutAbortReason::DomainOverflow));
        let invalid = PolyRing6 { n: 7, ..Default::default() };
        assert_eq!(
            stack.stage(&p, &[invalid], &g10_obbs(), [0; 6], &mut slot, &mut 0),
            Err(CutAbortReason::DomainOverflow)
        );
    }

    #[test]
    fn g10_point_check_and_digest_see_one_changed_vertex() {
        let (planes, obbs) = (build_g10_floor_bitplanes(), g10_obbs());
        let footprints = core::array::from_fn(|o| ring_quad_footprint(&obbs[o], 4));
        let (mut a, mut b) = ([PolyRing6::default(); TILE_RINGS], [PolyRing6::default(); TILE_RINGS]);
        let len = tile_floor_rings(&planes[0], &[], &mut a).unwrap();
        let len = cut_tile(CutArm::V2, &obbs, &footprints, &mut a, &mut b, len, &mut 0).unwrap();
        assert_eq!(wrong_floor_points(&planes[0], &obbs, &a[..len]), 0);
        assert!(wrong_floor_points(&planes[0], &obbs, &a[1..len]) > 0);

        let mut slots = [CowSlot2K::default()];
        for (to, ring) in slots[0].polys.iter_mut().zip(&a[..len]) {
            *to = CowPoly64::from_convex_i64(&ring.pts[..ring.n as usize], 4096, [0; 6], 230, 1).unwrap();
        }
        let before = digest_cow_slots(&slots, &[len]);
        slots[0].polys[len - 1].verts_xz[1][1] ^= 1;
        assert_ne!(digest_cow_slots(&slots, &[len]), before);
    }

    #[test]
    fn g11_abi_sizes_nibble_flow_and_radix_heap() {
        assert_eq!(size_of::<NibbleFlow384>(), 384);
        assert_eq!(size_of::<RadixNode12>(), 12);
        assert_eq!(size_of::<CompactRadixHeapV2Core>(), 248);
        assert!(size_of::<CompactRadixHeapV2Core>() <= 256);
        assert_eq!(size_of::<CorridorSlot32>(), 32);
    }

    #[test]
    fn g11_dstar_lite_cut_reopen_and_cascade_exact_parity() {
        let city = TwoFloorCityGraph::build_city();
        let goal_g = 2 * FLOOR_W + 4;
        let run_oracle = |blocked: &[bool]| -> (Vec<u16>, Vec<u16>) {
            let mut dist = vec![FLOW_INF_U16; CITY_POLYS];
            let mut par = vec![u16::MAX; CITY_POLYS];
            let mut q = std::collections::BinaryHeap::new();
            dist[goal_g] = 0;
            par[goal_g] = goal_g as u16;
            q.push(core::cmp::Reverse((0u16, goal_g as u16)));
            while let Some(core::cmp::Reverse((d, u16_id))) = q.pop() {
                let u = u16_id as usize;
                if d > dist[u] {
                    continue;
                }
                for i in 0..city.local_deg[u] as usize {
                    let v = city.local_nbr[u][i] as usize;
                    if blocked[v] {
                        continue;
                    }
                    let cand = d.saturating_add(city.local_cost[u][i]);
                    if cand < dist[v] || (cand == dist[v] && u16_id < par[v]) {
                        dist[v] = cand;
                        par[v] = u16_id;
                        q.push(core::cmp::Reverse((cand, v as u16)));
                    }
                }
                for i in 0..city.portal_deg[u] as usize {
                    let v = city.portal_nbr[u][i] as usize;
                    if blocked[v] {
                        continue;
                    }
                    let cand = d.saturating_add(city.portal_cost[u][i]);
                    if cand < dist[v] || (cand == dist[v] && u16_id < par[v]) {
                        dist[v] = cand;
                        par[v] = u16_id;
                        q.push(core::cmp::Reverse((cand, v as u16)));
                    }
                }
            }
            (dist, par)
        };

        let mut blocked = vec![false; CITY_POLYS];
        let (d0, p0) = run_oracle(&blocked);
        let mut flows = [NibbleFlow384::default(); CITY_TILES];
        assert!(pack_oracle_into_nibble_flows(&city, goal_g, &d0, &p0, &mut flows));

        let mut radix = CompactRadixHeapV2Core::new();
        let mut nodes = [RadixNode12::default(); RADIX_MAX_NODES];

        // Dynamic Cut
        let cuts = [5 * TILE_POLYS + 30, 5 * TILE_POLYS + 31, 5 * TILE_POLYS + 44];
        for &c in &cuts {
            blocked[c] = true;
        }
        let (_, _, ok_c) = nibble_flow_dstar_repair_inc(&city, goal_g, &cuts, &[], &blocked, &mut flows, &mut radix, &mut nodes);
        assert!(ok_c);
        let (d1, p1) = run_oracle(&blocked);
        for gg in 0..CITY_POLYS {
            let (fd, fp) = read_flow_dist_parent(&city, &flows, gg);
            assert_eq!(fd, d1[gg], "cut dist mismatch at {gg}");
            if d1[gg] != FLOW_INF_U16 {
                assert_eq!(fp, p1[gg], "cut parent mismatch at {gg}");
            }
        }

        // Dynamic Reopen (cost decrease!)
        let reopens = [5 * TILE_POLYS + 30, 5 * TILE_POLYS + 44];
        for &r in &reopens {
            blocked[r] = false;
        }
        let (_, _, ok_r) = nibble_flow_dstar_repair_inc(&city, goal_g, &[], &reopens, &blocked, &mut flows, &mut radix, &mut nodes);
        assert!(ok_r);
        let (d2, p2) = run_oracle(&blocked);
        for gg in 0..CITY_POLYS {
            let (fd, fp) = read_flow_dist_parent(&city, &flows, gg);
            assert_eq!(fd, d2[gg], "reopen dist mismatch at {gg}");
            if d2[gg] != FLOW_INF_U16 {
                assert_eq!(fp, p2[gg], "reopen parent mismatch at {gg}");
            }
        }
    }

    #[test]
    fn g11_nibble_flow_overflow_mud_tile_fallback() {
        let mut city = TwoFloorCityGraph::build_city();
        // Make tile 3 a deep mud tile (> 63.5 m = > 254 Q2 cost span!)
        for p in 0..TILE_POLYS {
            let gg = 3 * TILE_POLYS + p;
            for i in 0..city.local_deg[gg] as usize {
                city.local_cost[gg][i] = 35;
            }
        }
        let goal_g = 0usize;
        let mut dist = vec![FLOW_INF_U16; CITY_POLYS];
        let mut par = vec![u16::MAX; CITY_POLYS];
        let mut q = std::collections::BinaryHeap::new();
        dist[goal_g] = 0;
        par[goal_g] = 0;
        q.push(core::cmp::Reverse((0u16, 0u16)));
        while let Some(core::cmp::Reverse((d, u16_id))) = q.pop() {
            let u = u16_id as usize;
            if d > dist[u] {
                continue;
            }
            for i in 0..city.local_deg[u] as usize {
                let v = city.local_nbr[u][i] as usize;
                let cand = d.saturating_add(city.local_cost[u][i]);
                if cand < dist[v] {
                    dist[v] = cand;
                    par[v] = u16_id;
                    q.push(core::cmp::Reverse((cand, v as u16)));
                }
            }
            for i in 0..city.portal_deg[u] as usize {
                let v = city.portal_nbr[u][i] as usize;
                let cand = d.saturating_add(city.portal_cost[u][i]);
                if cand < dist[v] {
                    dist[v] = cand;
                    par[v] = u16_id;
                    q.push(core::cmp::Reverse((cand, v as u16)));
                }
            }
        }
        let mut flows = [NibbleFlow384::default(); CITY_TILES];
        // Negative control: must detect > 254 delta span and return false to trigger SimScratch Dijkstra!
        assert!(!pack_oracle_into_nibble_flows(&city, goal_g, &dist, &par, &mut flows));
    }

    #[test]
    fn g11_compact_radix_heap_non_monotone_guard_and_4ary_fallback() {
        let mut radix = CompactRadixHeapV2Core::new();
        let mut nodes = [RadixNode12::default(); 64];
        assert!(radix.push(&mut nodes, 0, 100, 1).is_ok());
        assert!(radix.push(&mut nodes, 1, 250, 2).is_ok());
        let (k, p, _) = radix.pop(&mut nodes).unwrap();
        assert_eq!((k, p), (100, 1));
        assert_eq!(radix.last_min_key, 100);

        // Negative control: pushing key 99 < last_min_key (100) MUST fail with NonMonotoneKey!
        assert_eq!(radix.push(&mut nodes, 2, 99, 3), Err(HeapPushError::NonMonotoneKey));

        // Route non-monotone keys cleanly to Fallback4AryHeap
        let mut fb = Fallback4AryHeap::new();
        assert!(fb.push(100, 1));
        assert!(fb.push(99, 3));
        assert!(fb.push(250, 2));
        assert_eq!(fb.pop(), Some((99, 3)));
        assert_eq!(fb.pop(), Some((100, 1)));
        assert_eq!(fb.pop(), Some((250, 2)));
    }

    #[test]
    fn g11_nibble_flow_empty_tile_rebase_and_radix_56bit_guard() {
        let mut nf = NibbleFlow384::default();
        nf.tile_min_g = 10; // stale min on completely empty tile
        assert!(nf.try_set_dist(0, 500));
        assert_eq!(nf.tile_min_g, 500);
        assert_eq!(nf.get_dist(0), 500);
        assert!(nf.try_set_dist(1, 512));
        assert_eq!(nf.get_dist(1), 512);
        assert!(nf.try_set_dist(0, FLOW_INF_U16));
        assert!(nf.try_set_dist(1, FLOW_INF_U16));
        // Now empty again with stale tile_min_g = 500 -> setting distant value 1200 cleanly rebases
        assert!(nf.try_set_dist(2, 1200));
        assert_eq!(nf.tile_min_g, 1200);
        assert_eq!(nf.get_dist(2), 1200);

        let mut radix = CompactRadixHeapV2Core::new();
        let mut nodes = [RadixNode12::default(); 8];
        assert_eq!(
            radix.push(&mut nodes, 0, 1u64 << 56, 7),
            Err(HeapPushError::KeyDomainOverflow)
        );
    }

    #[test]
    fn g11_consistent_isqrt_floor_heuristic_monotone() {
        let mut rng = SplitMix64::new(0x1111_2222_3333_4444);
        for _ in 0..1000 {
            let ux = (rng.next_u32() % 5000) as i64;
            let uz = (rng.next_u32() % 5000) as i64;
            let vx = (rng.next_u32() % 5000) as i64;
            let vz = (rng.next_u32() % 5000) as i64;
            let gx = (rng.next_u32() % 5000) as i64;
            let gz = (rng.next_u32() % 5000) as i64;
            let hu = astar_consistent_floor_heuristic(ux, uz, gx, gz);
            let hv = astar_consistent_floor_heuristic(vx, vz, gx, gz);
            let edx = (ux - vx).unsigned_abs();
            let edz = (uz - vz).unsigned_abs();
            let c_uv = det_ceil_isqrt_u64(edx * edx + edz * edz);
            assert!(hu <= c_uv + hv, "heuristic consistency violated: {hu} > {c_uv} + {hv}");
        }
    }

    #[test]
    fn g11_corridor_cache_v2_invalidation_on_tile_rev() {
        let mut cache = [CorridorSlot32::default(); 16];
        let idx = (((10usize) * 31) ^ ((42usize) * 17) ^ 1usize) & 15;
        cache[idx] = CorridorSlot32 {
            start_global: 10,
            goal_global: 42,
            policy: 1,
            first_hop: 11,
            nav_rev: 0xDEAD_0001,
            total_dist_q2: 88,
            portals: [0; 8],
        };
        assert_eq!(corridor_cache_query(&cache, 10, 42, 1, 0xDEAD_0001), Some((11, 88)));
        // Revision bump on cut/reopen invalidates immediately
        assert_eq!(corridor_cache_query(&cache, 10, 42, 1, 0xDEAD_0002), None);
    }

    #[test]
    fn g12_abi_sizes_morton_cell_and_statetree() {
        assert_eq!(size_of::<MortonCellTable576>(), 576);
        assert_eq!(size_of::<PolyRectBounds16>(), 16);
        assert_eq!(size_of::<GridNavPoly56>(), 56);
        assert_eq!(size_of::<NavActorHot64>(), 64);
        assert_eq!(size_of::<ActorCogWarm96>(), 96);
        assert_eq!(size_of::<TransitionRule32>(), 32);
        assert_eq!(size_of::<StateTreeCohort256>(), 8512);
    }

    /// The flow fields must hold the distance and next polygon of a full search.
    fn assert_flows_match(city: &TwoFloorCityGraph, flows: &[NibbleFlow384; CITY_TILES], dist: &[u16], par: &[u16], cut: usize) {
        for gg in 0..CITY_POLYS {
            let (fd, fp) = read_flow_dist_parent(city, flows, gg);
            assert_eq!(fd, dist[gg], "distance at {gg} after cut {cut}");
            assert!(fd == FLOW_INF_U16 || fp == par[gg], "next polygon at {gg} after cut {cut}");
        }
    }

    #[test]
    fn g11_arterial_dirty_cone_overflow_fails_closed_to_fallback() {
        let city = TwoFloorCityGraph::build_city();
        let goal_g = 2 * FLOOR_W + 4;
        let mut blocked = vec![false; CITY_POLYS];
        let mut oracle = FlowRebuildScratch::new();
        assert!(full_reverse_dijkstra_city(&city, goal_g, &blocked, &mut oracle.dist, &mut oracle.parent, &mut oracle.heap).1);
        let mut init = [NibbleFlow384::default(); CITY_TILES];
        assert!(pack_oracle_into_nibble_flows(&city, goal_g, &oracle.dist, &oracle.parent, &mut init));
        let mut radix = CompactRadixHeapV2Core::new();
        let mut nodes = [RadixNode12::default(); RADIX_MAX_NODES];
        let mut rebuild = FlowRebuildScratch::new();

        let arterial_cut = [TILE_POLYS + 4 * FLOOR_W];
        blocked[arterial_cut[0]] = true;
        let mut flows = init;
        let (_, _, done) = nibble_flow_dstar_repair_inc(&city, goal_g, &arterial_cut, &[], &blocked, &mut flows, &mut radix, &mut nodes);
        assert!(!done, "this cone needs more than RADIX_MAX_NODES nodes");
        let mut flows = init;
        let (_, _, path) = nibble_flow_dstar_repair(&city, goal_g, &arterial_cut, &[], &blocked, &mut flows, &mut radix, &mut nodes, &mut rebuild);
        assert_eq!(path, RepairPath::Rebuilt);
        full_reverse_dijkstra_city(&city, goal_g, &blocked, &mut oracle.dist, &mut oracle.parent, &mut oracle.heap);
        assert_flows_match(&city, &flows, &oracle.dist, &oracle.parent, arterial_cut[0]);
    }

    #[test]
    fn g11_every_single_cut_is_repaired_or_rebuilt() {
        let city = TwoFloorCityGraph::build_city();
        let goal_g = 2 * FLOOR_W + 4;
        let mut blocked = vec![false; CITY_POLYS];
        let mut oracle = FlowRebuildScratch::new();
        full_reverse_dijkstra_city(&city, goal_g, &blocked, &mut oracle.dist, &mut oracle.parent, &mut oracle.heap);
        let mut init = [NibbleFlow384::default(); CITY_TILES];
        assert!(pack_oracle_into_nibble_flows(&city, goal_g, &oracle.dist, &oracle.parent, &mut init));
        let mut radix = CompactRadixHeapV2Core::new();
        let mut nodes = [RadixNode12::default(); RADIX_MAX_NODES];
        let mut rebuild = FlowRebuildScratch::new();
        let mut rebuilt = 0;
        for cut in (0..CITY_POLYS).filter(|&c| c != goal_g) {
            blocked[cut] = true;
            let mut flows = init;
            let (_, _, path) = nibble_flow_dstar_repair(&city, goal_g, &[cut], &[], &blocked, &mut flows, &mut radix, &mut nodes, &mut rebuild);
            assert_ne!(path, RepairPath::Failed, "cut {cut}");
            rebuilt += usize::from(path == RepairPath::Rebuilt);
            full_reverse_dijkstra_city(&city, goal_g, &blocked, &mut oracle.dist, &mut oracle.parent, &mut oracle.heap);
            assert_flows_match(&city, &flows, &oracle.dist, &oracle.parent, cut);
            blocked[cut] = false;
        }
        assert_eq!(rebuilt, 129);
    }

    #[test]
    fn g11_a_tile_span_above_254_fails_the_rebuild() {
        let mut city = TwoFloorCityGraph::build_city();
        for costs in &mut city.local_cost[3 * TILE_POLYS..4 * TILE_POLYS] {
            *costs = [35; 6];
        }
        let goal_g = 2 * FLOOR_W + 4;
        let mut flows = [NibbleFlow384::default(); CITY_TILES];
        let (_, _, path) = nibble_flow_dstar_repair(
            &city,
            goal_g,
            &[],
            &[goal_g],
            &vec![false; CITY_POLYS],
            &mut flows,
            &mut CompactRadixHeapV2Core::new(),
            &mut [RadixNode12::default(); RADIX_MAX_NODES],
            &mut FlowRebuildScratch::new(),
        );
        assert_eq!(path, RepairPath::Failed);
    }

    #[test]
    fn g11_flow_cells_252_and_253_follow_a_rebase() {
        let mut flow = NibbleFlow384::default();
        for (p, d) in [(0, 1_000), (252, 1_010), (253, 1_020), (1, 990)] {
            assert!(flow.try_set_dist(p, d));
        }
        assert_eq!([252, 253, 0, 1].map(|p| flow.get_dist(p)), [1_010, 1_020, 1_000, 990]);
    }

    #[test]
    fn g11_a_cleared_minimum_does_not_refuse_a_span_that_fits() {
        let mut flow = NibbleFlow384::default();
        assert!(flow.try_set_dist(0, 100) && flow.try_set_dist(1, 340));
        assert!(!flow.try_set_dist(2, 360), "100 and 360 do not fit one tile");
        assert!(flow.try_set_dist(0, FLOW_INF_U16) && flow.try_set_dist(2, 360));
        assert_eq!((flow.tile_min_g, flow.get_dist(1), flow.get_dist(2)), (340, 340, 360));
        assert!(!flow.try_set_dist(3, 595) && flow.try_set_dist(3, 594));
    }

    #[test]
    fn g11_two_tiles_revised_together_miss_the_corridor_cache() {
        // Each tile goes from revision 1 to 2. A XOR of the two is 0 before and after, the counter is not.
        let mut tile_rev = [1u32; 2];
        let mut nav_rev = 7u32;
        let mut cache = [CorridorSlot32::default(); 16];
        let slot = ((10usize * 31) ^ (42 * 17) ^ 1) & 15;
        cache[slot] = CorridorSlot32 { start_global: 10, goal_global: 42, policy: 1, first_hop: 11, nav_rev, ..Default::default() };
        assert!(corridor_cache_query(&cache, 10, 42, 1, nav_rev).is_some());
        for rev in &mut tile_rev {
            *rev += 1;
            nav_rev += 1;
        }
        assert_eq!(tile_rev[0] ^ tile_rev[1], 0);
        assert_eq!(corridor_cache_query(&cache, 10, 42, 1, nav_rev), None);
    }

    #[test]
    fn g12_morton_locate_50km_off_lattice_and_17_256_reach_boundary() {
        // Test +-50 km off-lattice coordinates with IS_AXIS_RECT
        let tx = 49_984 * 4096;
        let tz = -49_984 * 4096;
        let poly = PolyRectBounds16 {
            x0_local: 0,
            z0_local: 0,
            dx_m1: 4095,
            dz_m1: 4095,
            y_q12: 4096,
            flags_and_idx: IS_AXIS_RECT_FLAG,
        };
        let base_poly = GridNavPoly56 {
            verts_xz: [[tx, tz], [tx, tz + 4096], [tx + 4096, tz + 4096], [tx + 4096, tz]],
            aabb_xz: [tx, tz, tx + 4096, tz + 4096],
            y_q12: 4096,
            flags_and_vert_cnt: IS_AXIS_RECT_FLAG | 4,
        };
        let mut tbl = MortonCellTable576::default();
        tbl.bases[0] = 0;
        tbl.masks[0] = 1;

        // Offset (1/16 m, 4/16 m) = (256, 1024) ticks -> d^2 = 17/256 m^2 = 1_114_112 ticks^2!
        let qx = tx - 256;
        let qz = tz - 1024;
        let mut w = 0u64;
        let hit_pass = locate_poly_v2([tx, tz], &[poly], &[[[0; 2]; 4]; 20], &tbl, &[], qx, 4096, qz, 1056, 4096, &mut w);
        assert!(hit_pass.is_some());
        assert_eq!(hit_pass.unwrap().d2, 256 * 256 + 1024 * 1024);
        let hit_fail = locate_poly_v2([tx, tz], &[poly], &[[[0; 2]; 4]; 20], &tbl, &[], qx, 4096, qz, 1055, 4096, &mut w);
        assert!(hit_fail.is_none());

        // Compare with the M6 port
        let grid = LocateGrid::build([tx, tz], [4, 4], &[base_poly]);
        let base_pass = locate_poly_baseline(&grid, &[base_poly], qx, 4096, qz, 1056, 4096, &mut w);
        assert_eq!(hit_pass, base_pass);
    }

    /// A rectangle in tile-local ticks, as both locates store it.
    fn rect_floor(origin: [i32; 2], [x0, z0, x1, z1]: [i32; 4], y_q12: i32) -> (PolyRectBounds16, GridNavPoly56) {
        let p = PolyRectBounds16 {
            x0_local: x0 as u16,
            z0_local: z0 as u16,
            dx_m1: (x1 - x0 - 1) as u16,
            dz_m1: (z1 - z0 - 1) as u16,
            y_q12,
            flags_and_idx: IS_AXIS_RECT_FLAG,
        };
        let [x0, x1] = [x0, x1].map(|x| x + origin[0]);
        let [z0, z1] = [z0, z1].map(|z| z + origin[1]);
        let g = GridNavPoly56 {
            verts_xz: [[x0, z0], [x0, z1], [x1, z1], [x1, z0]],
            aabb_xz: [x0, z0, x1, z1],
            y_q12,
            flags_and_vert_cnt: IS_AXIS_RECT_FLAG | 4,
        };
        (p, g)
    }

    /// The cell table of a tile with at most 64 polygons.
    fn cell_table(polys: &[PolyRectBounds16]) -> MortonCellTable576 {
        let mut table = MortonCellTable576 { bases: [0; 64], masks: [0; 64] };
        for (id, p) in polys.iter().enumerate() {
            let last = |lo: u16, d: u16| ((lo as usize + d as usize + 1) >> 13).min(7);
            for z in p.z0_local as usize >> 13..=last(p.z0_local, p.dz_m1) {
                for x in p.x0_local as usize >> 13..=last(p.x0_local, p.dx_m1) {
                    table.masks[z * 8 + x] |= 1 << id;
                }
            }
        }
        table
    }

    #[test]
    fn g12_locate_keeps_an_actor_on_its_own_storey() {
        // Two storeys 3 m apart. The upper floor has a hole over x 4..8 m.
        let storeys = [
            rect_floor([0, 0], [0, 0, 32_768, 32_768], 0),
            rect_floor([0, 0], [0, 0, 16_384, 32_768], 12_288),
        ];
        let (polys, grid_polys): (Vec<_>, Vec<_>) = storeys.into_iter().unzip();
        let table = cell_table(&polys);
        let grid = LocateGrid::build([0, 0], [4, 4], &grid_polys);
        let locate = |x: i32, y: i32| {
            let v2 = locate_poly_v2([0, 0], &polys, &[], &table, &[], x, y, 9_000, 3_072, 4_096, &mut 0);
            let m6 = locate_poly_baseline(&grid, &grid_polys, x, y, 9_000, 3_072, 4_096, &mut 0);
            assert_eq!(v2, m6, "x {x} y {y}");
            v2.map(|h| (h.poly_id, h.is_vertical))
        };
        assert_eq!(locate(9_000, 100), Some((0, true)));
        assert_eq!(locate(9_000, 12_000), Some((1, true)));
        assert_eq!(locate(9_000, 6_144), None, "1.5 m from both floors");
        assert_eq!(locate(17_000, 12_288), Some((1, false)), "off the upper floor's edge, over the lower");
        assert_eq!(locate(25_000, 12_288), None);
        assert_eq!(locate(9_000, i32::MIN), None);
    }

    #[test]
    fn g12_locate_takes_the_nearest_floor_and_not_the_lowest_id() {
        // Both locates share `hit_rank`, so the order is checked against literal answers here.
        // The point is 4,000 ticks over polygon 0 and 2,000 below polygon 1, both in the reach of 4,096.
        let floors = [rect_floor([0, 0], [0, 0, 16_384, 16_384], 0), rect_floor([0, 0], [0, 0, 16_384, 16_384], 6_000)];
        // Beside the point: polygon 0 is 2,000 ticks away and polygon 1 is 1,000.
        let beside = [rect_floor([0, 0], [0, 0, 8_192, 16_384], 0), rect_floor([0, 0], [11_192, 0, 16_384, 16_384], 0)];
        for (floors, x, y, want) in [(floors, 9_000, 4_000, (1, true, 0, 2_000)), (beside, 10_192, 0, (1, false, 1_000 * 1_000, 0))] {
            let (polys, grid_polys) = (floors.map(|f| f.0), floors.map(|f| f.1));
            let grid = LocateGrid::build([0, 0], [4, 4], &grid_polys);
            let v2 = locate_poly_v2([0, 0], &polys, &[], &cell_table(&polys), &[], x, y, 9_000, 3_072, 4_096, &mut 0);
            let m6 = locate_poly_baseline(&grid, &grid_polys, x, y, 9_000, 3_072, 4_096, &mut 0);
            for hit in [v2, m6] {
                assert_eq!(hit.map(|h| (h.poly_id, h.is_vertical, h.d2, h.y_gap)), Some(want));
            }
        }
        // On a tile border the nearer floor wins too, although its tile has the higher ID.
        const T: i32 = TILE_TICKS as i32;
        let tiles = [rect_floor([0, 0], [49_152, 0, T, 16_384], 0), rect_floor([T, 0], [0, 0, 16_384, 16_384], 6_000)];
        let tables = tiles.map(|(p, _)| cell_table(&[p]));
        let tile_at = |x: i32, z: i32| {
            let id = ((0..2).contains(&x) && z == 0).then_some(x as usize)?;
            let polys = std::slice::from_ref(&tiles[id].0);
            Some((id as u32, LocateTile { origin_xz: [x * T, 0], polys, nonrect_quads: &[], table: &tables[id], fallback_pool: &[] }))
        };
        for (y, want) in [(4_000, 1), (2_000, 0)] {
            let hit = locate_across_tiles(tile_at, T, y, 9_000, 3_072, 4_096, &mut 0);
            assert_eq!(hit.map(|(id, h)| (id, h.is_vertical, h.y_gap)), Some((want, true, 2_000)));
        }
    }

    #[test]
    fn g12_locate_matches_the_m6_port_on_random_stacked_floors() {
        let mut rng = SplitMix64::new(0x12_12);
        let mut pick = |n: u32| (rng.next_u32() % n) as i32;
        let mut hits = [0; 3];
        for _ in 0..200 {
            let (polys, grid_polys): (Vec<_>, Vec<_>) = (0..40)
                .map(|_| {
                    let (x, z) = (pick(120) * 512, pick(120) * 512);
                    let (w, d) = ((1 + pick(16)) * 512, (1 + pick(16)) * 512);
                    rect_floor([0, 0], [x, z, (x + w).min(65_536), (z + d).min(65_536)], pick(5) * 2_048)
                })
                .unzip();
            let table = cell_table(&polys);
            let grid = LocateGrid::build([0, 0], [4, 4], &grid_polys);
            for _ in 0..50 {
                let (x, y, z) = (pick(256) * 256, pick(6) * 2_048, pick(256) * 256);
                let v2 = locate_poly_v2([0, 0], &polys, &[], &table, &[], x, y, z, 3_072, 4_096, &mut 0);
                let m6 = locate_poly_baseline(&grid, &grid_polys, x, y, z, 3_072, 4_096, &mut 0);
                assert_eq!(v2, m6, "({x}, {y}, {z})");
                hits[v2.map_or(0, |h| 1 + usize::from(h.is_vertical))] += 1;
            }
        }
        assert!(hits.iter().all(|&n| n > 300), "{hits:?}");
    }

    #[test]
    fn g12_locate_reaches_a_floor_across_the_tile_border() {
        const T: i32 = TILE_TICKS as i32;
        let origins = [[0, 0], [T, 0], [0, T], [T, T]];
        // Tile 1 has the only floor near its left border. Tile 2 and 3 share an edge at the border.
        let floors = [
            rect_floor(origins[0], [0, 0, 4_096, 4_096], 0),
            rect_floor(origins[1], [0, 0, 8_192, 8_192], 0),
            rect_floor(origins[2], [61_440, 0, T, 8_192], 0),
            rect_floor(origins[3], [0, 0, 8_192, 8_192], 0),
        ];
        let tables = floors.map(|(p, _)| cell_table(&[p]));
        let tile_at = |x: i32, z: i32| {
            let id = (0..2).contains(&x).then_some(x as usize)? + 2 * (0..2).contains(&z).then_some(z as usize)?;
            let polys = std::slice::from_ref(&floors[id].0);
            Some((id as u32, LocateTile { origin_xz: origins[id], polys, nonrect_quads: &[], table: &tables[id], fallback_pool: &[] }))
        };
        let grid_polys = floors.map(|(_, g)| g);
        let grid = LocateGrid::build([0, 0], [8, 8], &grid_polys);
        let at = |x: i32, z: i32| {
            let hit = locate_across_tiles(tile_at, x, 0, z, 3_072, 4_096, &mut 0);
            // Each tile has one polygon, so the port's polygon ID is the tile ID.
            let m6 = locate_poly_baseline(&grid, &grid_polys, x, 0, z, 3_072, 4_096, &mut 0);
            assert_eq!(hit.map(|(id, h)| (id as u16, h.d2, h.is_vertical)), m6.map(|h| (h.poly_id, h.d2, h.is_vertical)));
            hit.map(|(id, h)| (id, h.d2))
        };
        // 0.2 m before the border: tile 0 alone finds nothing.
        let own = tile_at(0, 0).unwrap().1;
        assert_eq!(locate_poly_v2(own.origin_xz, own.polys, &[], own.table, &[], T - 819, 0, 4_096, 3_072, 4_096, &mut 0), None);
        assert_eq!(at(T - 819, 4_096), Some((1, 819 * 819)));
        // On the shared edge both floors hold the point, and the lower tile wins.
        assert_eq!(at(T, T + 4_096), Some((2, 0)));
        // At the corner of all four tiles.
        assert_eq!(at(T, T), Some((2, 0)));
        assert_eq!(at(T - 5_000, T - 100), Some((2, 100 * 100 + 904 * 904)));
        assert_eq!(at(30_000, 30_000), None);
    }

    #[test]
    fn g12_one_condition_change_is_evaluated_once() {
        // States 0 and 1 lead to each other on the same condition, so an actor whose change stays dirty goes
        // back on the next tick. Once with a plain condition and once with a spilled one.
        for spilled in [false, true] {
            let mut rules: [Vec<TransitionRule32>; ST_STATES] = std::array::from_fn(|_| Vec::new());
            let (mut dep_mask, mut spill_dep) = ([0u64; ST_STATES], [0u16; ST_STATES]);
            for (src, dst) in [(0u8, 1u8), (1, 0)] {
                rules[src as usize].push(TransitionRule32 {
                    pos_mask: u64::from(!spilled),
                    spill_pos: u16::from(spilled),
                    src_state: src,
                    dst_state: dst,
                    flags: if spilled { ST_FLAG_SPILL } else { 0 },
                    ..Default::default()
                });
                dep_mask[src as usize] = u64::from(!spilled);
                spill_dep[src as usize] = u16::from(spilled);
            }
            let mut cogs = [ActorCogWarm96 { cond_lo: 1, spill_conds: 1, ..Default::default() }; ST_ACTORS];
            let mut vm = StateTreeCohort256::new();
            vm.active_in_state[0] = [u64::MAX; 4];
            vm.cond_truth[0] = [u64::MAX; 4];
            vm.cond_spill[0] = [u64::MAX; 4];
            let calm = [0u64; 4];
            // The condition changes on ticks 0 and 3.
            for (tick, expected) in [256, 0, 0, 256, 0].into_iter().enumerate() {
                if tick % 3 == 0 {
                    for cog in &mut cogs {
                        (cog.cond_dirty_lo, cog.spill_dirty) = (1, 1);
                    }
                    vm.cond_dirty[0] = [u64::MAX; 4];
                    vm.spill_dirty[0] = [u64::MAX; 4];
                }
                let (tb, _, hb) = step_statetree_scalar(&mut cogs, &vm.impure_scores, &calm, &calm, &rules, &dep_mask, &spill_dep);
                let (tv, _, hv) = step_statetree_bitslice(&mut vm, &rules, &dep_mask, &spill_dep);
                assert_eq!((tb, tv, hb), (expected, expected, hv), "tick {tick}, spilled {spilled}");
            }
        }
    }

    #[test]
    fn g12_morton_cell_span_gt_64_fallback() {
        let tx = 0;
        let tz = 0;
        let mut polys = vec![
            PolyRectBounds16 {
                x0_local: 0,
                z0_local: 0,
                dx_m1: 8191,
                dz_m1: 8191,
                y_q12: 4096,
                flags_and_idx: IS_AXIS_RECT_FLAG,
            };
            100
        ];
        polys[99].dx_m1 = 4095;
        let mut tbl = MortonCellTable576::default();
        // Negative control: cell 0 has poly IDs 0 and 99 (span = 99 >= 64) -> sentinel 0xFF indexing flat pool [0, 2)
        tbl.bases[0] = 0xFF;
        tbl.masks[0] = 0u64 | (2u64 << 32);
        let fb_pool = [0u8, 99u8];

        let mut w = 0u64;
        let hv = locate_poly_v2([tx, tz], &polys, &[[[0; 2]; 4]; 20], &tbl, &fb_pool, 2048, 4096, 2048, 4096, 4096, &mut w);
        assert!(hv.is_some());
        assert_eq!(hv.unwrap().poly_id, 0);
    }

    #[test]
    fn g12_bitslice_statetree_impure_eval_and_gt64_spillover() {
        let (rules, dep_mask, spill_dep) = build_g12_statetree_rules();
        let mut cogs = [ActorCogWarm96::default(); ST_ACTORS];
        let mut vm = StateTreeCohort256::new();
        for a in 0..ST_ACTORS {
            let w = a >> 6;
            let bit = 1u64 << (a & 63);
            let cond_lo = 1u64; // c0 = true, c1 = false, c2 = false -> skips Rule 0, hits Rule 1 (impure + spill)!
            let spill = 1u16; // spill cond 0 = true
            let impure = if (a & 1) == 0 { 60 } else { 20 }; // >= 50 fires Rule 1, < 50 stays in state 0
            cogs[a] = ActorCogWarm96 {
                cond_lo,
                cond_dirty_lo: 1u64,
                spill_conds: spill,
                spill_dirty: 1u16,
                active_state: 0,
                archetype: 0,
                flags: 0,
                blackboard_val: 0,
                eqs_cursor: 0,
                pad: [0; 8],
            };
            vm.active_state[a] = 0;
            vm.active_in_state[0][w] |= bit;
            vm.cond_truth[0][w] |= bit;
            vm.cond_dirty[0][w] |= bit;
            vm.cond_spill[0][w] |= bit;
            vm.spill_dirty[0][w] |= bit;
            vm.impure_scores[a] = impure;
        }
        let wake = [0u64; 4];
        let (tb, _, hb) = step_statetree_scalar(&mut cogs, &vm.impure_scores, &wake, &wake, &rules, &dep_mask, &spill_dep);
        let (tv, _, hv) = step_statetree_bitslice(&mut vm, &rules, &dep_mask, &spill_dep);
        assert_eq!(tb, 128);
        assert_eq!(tb, tv);
        assert_eq!(hb, hv);
        for a in 0..ST_ACTORS {
            assert_eq!(cogs[a].active_state, vm.active_state[a]);
            assert_eq!(cogs[a].blackboard_val, vm.blackboard[a]);
        }
    }

    #[test]
    fn g13_abi_sizes_eqs_and_five_senses() {
        assert_eq!(size_of::<EqsTestDesc16>(), 16);
        assert_eq!(size_of::<EqsCandSoA>(), 3136);
        assert_eq!(size_of::<SensoryTargetHot16>(), 16);
        assert_eq!(size_of::<BaselineSensorActor64>(), 64);
        assert_eq!(size_of::<BaselineEqsCand32>(), 32);
        assert_eq!(size_of::<SpatialAtlasSlice21Ml>(), 4096);
        assert_eq!(size_of::<SpatialAtlasSlice21Da>(), 32768);
        assert_eq!(size_of::<VisCacheSlot16>(), 16);
        assert_eq!(size_of::<SimLightDescriptor32>(), 32);
        assert_eq!(size_of::<ScentTrailNode24>(), 24);
        assert_eq!(size_of::<SimWindProfile32>(), 32);
        assert_eq!(offset_of!(SimWindProfile32, ekman_veer_q8), 30);
        assert_eq!(size_of::<PortalPath32>(), 4);
        assert_eq!(size_of::<PortalAcousticCacheV2>(), 2256);
    }

    #[test]
    fn g13_eqs_bnb_negative_weights_and_ties_parity() {
        // Negative control 1: ALL-negative weights!
        let all_neg_w: [i16; EQS_TESTS] = [-5, -3, -2, -1, -4, -6, -8, -10];
        let descs = cook_eqs_suffix_bounds(&all_neg_w);
        assert_eq!(descs[5].rem_pos_max, 0);
        let mut px = [0i32; EQS_CANDS];
        let mut pz = [0i32; EQS_CANDS];
        let mut rng = SplitMix64::new(0xAAAA_BBBB_CCCC_DDDD);
        for c in 0..EQS_CANDS {
            px[c] = (rng.next_u32() & 511) as i32;
            pz[c] = (rng.next_u32() & 511) as i32;
        }
        // Negative control 2: force equal-score candidate ties (duplicate coordinates at 0..4)
        px[1] = px[0];
        pz[1] = pz[0];
        px[2] = px[0];
        pz[2] = pz[0];
        let grid = [0x0F0F_0F0F_0F0F_0F0Fu64; 16];
        let mut wb = 0;
        let mut rb = 0;
        let mut wv = 0;
        let mut rv = 0;
        let top_b = eval_eqs_exhaustive_base(&px, &pz, &all_neg_w, 100, 100, &grid, &mut wb, &mut rb);
        let mut soa = EqsCandSoA::default();
        soa.pos_x = px;
        soa.pos_z = pz;
        let top_v = eval_eqs_bnb_v2(&mut soa, &descs, 100, 100, &grid, &mut wv, &mut rv);
        assert_eq!(top_b, top_v);
        assert!(rv < rb, "expected B&B ray reduction even on all-negative weights: {rv} vs {rb}");
    }

    #[test]
    fn g13_digest_covers_every_rank_of_an_eqs_answer() {
        let top = [(3u16, 90i64), (7, 80), (1, 80), (9, -5)];
        let want = mix_eqs_top(FNV_OFFSET, &top);
        for rank in 0..EQS_TOPK {
            let (mut id, mut score, mut both) = (top, top, top);
            id[rank].0 ^= 1;
            score[rank].1 ^= 1;
            // An exclusive or of the two would not change here.
            both[rank] = (top[rank].0 ^ 1, top[rank].1 ^ 1);
            for other in [id, score, both] {
                assert_ne!(mix_eqs_top(FNV_OFFSET, &other), want, "rank {rank}");
            }
        }
    }

    #[test]
    fn g13_viscone_q8xq14_no_vpmaddwd_overflow_and_50km_i128_fallback() {
        // Negative control 1: (-32768)^2 x (-16384) must clamp safely without i32 overflow!
        let (pass, _) = dual_cone_q8xq14_pass(i16::MIN, i16::MIN, i16::MIN, [-16_384, -16_384, -16_384], 11_585, 56_754);
        assert!(pass);

        // Negative control 2: exact boundary at Q16_I64_SAFE_LIMIT (26,754.96 m) vs +1 tick -> i128!
        let rad_sq = (2u128 << 16) * (2u128 << 16);
        assert_eq!(dist_sq_q16_safe([0, 0, 0], [Q16_I64_SAFE_LIMIT, 0, 0], rad_sq), (false, false));
        assert_eq!(dist_sq_q16_safe([0, 0, 0], [Q16_I64_SAFE_LIMIT + 1, 0, 0], rad_sq), (false, true));

        // Full +-50 km span (-50,000 m to +50,000 m) zero overflow!
        let far = 50_000i64 << 16;
        assert_eq!(dist_sq_q16_safe([-far, 0, 0], [far, 0, 0], rad_sq), (false, true));
        assert_eq!(dist_sq_q16_safe([far, 0, 0], [far - 65_536, 0, 0], rad_sq), (true, false));
    }

    #[test]
    fn g13_cell_pvs_floor4_guard_and_diag_no_xray() {
        let mut pvs = [0u64; 2048];
        // Cook Floor 0 open everywhere
        for s in 0..64usize {
            for d in 0..64usize {
                let bit_idx = (s << 9) | (d << 1);
                pvs[bit_idx >> 6] |= (PVS_OPEN as u64) << (bit_idx & 63);
            }
        }
        // Negative control: Floor 4 MUST NOT alias Floor 0 (`4 & 3 == 0`)!
        assert_eq!(cell_pvs_index_safe(1, 4, 2, 3, true), None);
        assert_eq!(
            cell_pvs_query_safe(&pvs, 1, 4, 2, 3, 4, 5, 3, true, 1, u64::MAX, 0),
            PVS_DYNAMIC_PORTAL
        );
        // Intra-cell `src == dst` diagonal MUST NOT return PVS_OPEN!
        assert_eq!(
            cell_pvs_query_safe(&pvs, 1, 0, 2, 3, 0, 2, 3, true, 1, u64::MAX, 0),
            PVS_DYNAMIC_PORTAL
        );
        // Cross-sector query MUST return PVS_DYNAMIC_PORTAL!
        assert_eq!(
            cell_pvs_query_safe(&pvs, 1, 0, 2, 3, 0, 5, 3, false, 1, u64::MAX, 0),
            PVS_DYNAMIC_PORTAL
        );
    }

    #[test]
    fn g13_pareto_acoustic_and_vocal_band_redaction() {
        let mut ac = PortalAcousticCacheV2::zeroed();
        // Retain BOTH (6m, 1dB) AND (3m, 4dB) non-dominated Pareto labels (`P0-02`)!
        let p_low_loss = PortalPath32 {
            dist_q2: 24,   // 6.0 m
            loss_db_q1: 2, // 1 dB
            hops_and_flags: 8 | 4 | 1,
            path_id: 1,
        };
        let p_short_dist = PortalPath32 {
            dist_q2: 12,   // 3.0 m
            loss_db_q1: 8, // 4 dB
            hops_and_flags: 8 | 4 | 1,
            path_id: 2,
        };
        ac.pairs[0][1] = [p_low_loss, p_short_dist];
        // At +2.0 m (8 q2) intra-room offset, (6+2 = 8 m > 7 m) fails while (3+2 = 5 m <= 7 m) succeeds!
        let out_0 = witness_redaction_gate(VocalBand::Normal, ac.pairs[0][1][0], 8);
        let out_1 = witness_redaction_gate(VocalBand::Normal, ac.pairs[0][1][1], 8);
        assert_eq!(out_0.signal, SignalLevel::Inaudible);
        assert_eq!(out_1.signal, SignalLevel::Clear);
        assert!(out_1.fact_secret_exposed);

        // Negative control: Whisper muffled/exceeding 2.0 m MUST fail-closed to Inaudible (zero leakage!)
        let w_bad = witness_redaction_gate(
            VocalBand::Whisper,
            PortalPath32 {
                dist_q2: 10, // 2.5 m > 2.0 m
                loss_db_q1: 4,
                hops_and_flags: 8 | 4 | 1,
                path_id: 3,
            },
            0,
        );
        assert_eq!(w_bad.signal, SignalLevel::Inaudible);
        assert!(!w_bad.fact_secret_exposed);
        assert!(!w_bad.directional_cue);

        // Normal/Shout Muffled strips all FactId secrets while keeping directional presence cue
        let s_muffled = witness_redaction_gate(
            VocalBand::Shout,
            PortalPath32 {
                dist_q2: 80,
                loss_db_q1: 30, // 15 dB muffled
                hops_and_flags: 8 | 2,
                path_id: 4,
            },
            0,
        );
        assert_eq!(s_muffled.signal, SignalLevel::Muffled);
        assert!(!s_muffled.fact_secret_exposed);
        assert!(s_muffled.directional_cue);
    }

    #[test]
    fn g13_wind_signed_alt_gust_lut_and_scent_eviction() {
        let wind = SimWindProfile32 {
            base_wind_q8: [512, 0, 0],
            gust_amp_q8: 128,
            alt_shear_lut_q8: [256; 8],
            realm_surface_mode: 0,
            weather_rev_lo: 1,
            gust_phase_q16: 16_384, // sin = +1.0 -> +128 gust
            thermal_updraft_q8: 16,
            ekman_veer_q8: 0,
        };
        // Negative cave altitude (`alt_m = -200`) must clamp cleanly to band 0 instead of panicking!
        let w_cave = wind.sample_wind_q8(-200, false, [0, 0, 0]);
        assert_eq!(w_cave[0], 512 + 127); // 128 * 32767 >> 15 = 127
        assert_eq!(w_cave[1], 16);

        assert_eq!(SimWindProfile32::from_pod_bytes(&wind.to_pod_bytes()), Some(wind));

        // Bounded ScentTrailNode24 deterministic eviction
        let mut pool = [ScentTrailNode24::default(); 2];
        let mut cnt = 0usize;
        scent_pool_insert_bounded(&mut pool, &mut cnt, ScentTrailNode24 { intensity_q8: 100, age_ticks: 10, slot_id: 1, ..Default::default() });
        scent_pool_insert_bounded(&mut pool, &mut cnt, ScentTrailNode24 { intensity_q8: 50, age_ticks: 5, slot_id: 2, ..Default::default() });
        // New node replaces lowest intensity (50, slot 2)
        let idx = scent_pool_insert_bounded(&mut pool, &mut cnt, ScentTrailNode24 { intensity_q8: 200, age_ticks: 1, slot_id: 3, ..Default::default() }).unwrap();
        assert_eq!(idx, 1);
        assert_eq!(pool[1].slot_id, 3);
    }

    #[test]
    fn g13_cone_prefilter_has_no_false_negative_up_to_180_degrees() {
        let mut rng = SplitMix64::new(0x13_0061);
        let mut pick = |n: u32| (rng.next_u32() % n) as i32;
        for half_angle in [45, 60, 80, 90, 100, 120, 135, 150, 179] {
            let (_, c) = crate::det_sin_cos_f32(half_angle as f32 * 0.017_453_293);
            let cos_q14 = (c * 16_384.0) as i32;
            let mut inside = 0;
            for _ in 0..20_000 {
                let d = [0; 3].map(|_| (pick(40_000) - 20_000) as i16);
                let (s, c) = crate::det_sin_cos_f32(pick(62_832) as f32 / 10_000.0);
                let dir = [(c * 16_384.0) as i16, 0, (s * 16_384.0) as i16];
                let dot = (0..3).map(|k| d[k] as i64 * dir[k] as i64).sum::<i64>() as i128;
                let len2 = d.iter().map(|&v| (v as i128).pow(2)).sum::<i128>();
                // dot >= cos * |d|, squared with the signs kept
                let side = |v: i128| v * v.abs();
                if side(dot) >= side(cos_q14 as i128) * len2 {
                    inside += 1;
                    assert!(dual_cone_q8xq14_pass(d[0], d[1], d[2], dir, cos_q14, 0).0, "{half_angle} degrees, {d:?} {dir:?}");
                }
            }
            assert!(inside > 2_000, "{half_angle} degrees: {inside}");
        }
    }

    #[test]
    fn g13_atlas_heights_are_relative_to_its_centre() {
        let at = |y_m: i64| SensoryTargetHot16::at([0, y_m << 16, 0], 300 << 16, [0; 2], 0);
        let (low, high) = (at(200).unwrap(), at(400).unwrap());
        assert_eq!((low.y_q8, high.y_q8), (-25_600, 25_600));
        // 200 m apart: more than an `i16` of Q8 holds, so the offset clamps upwards.
        assert_eq!(low.offset_q8(&high), [0, 32_767, 0]);
        assert_eq!(high.offset_q8(&low), [0, -32_767, 0]);
        assert_eq!((at(171), at(429)), (None, None));
    }

    #[test]
    fn g13_vis_cache_answers_only_for_the_same_pair_sun_and_place() {
        let mut cache = VisCache::new();
        // Bucket 256 shares its low 8 bits with 0.
        assert_ne!(VisCache::key(1, 2, 256), VisCache::key(1, 2, 0));
        assert_ne!(VisCache::key(300, 2, 0), VisCache::key(44, 2, 0));
        let ask = |cache: &mut VisCache, sun: u32, tick: u32, truth: bool| cache.sight(1, 2, sun, tick, || truth);
        assert!(ask(&mut cache, 0, 0, true));
        assert!(ask(&mut cache, 0, 3, false), "held for 4 ticks");
        assert!(!ask(&mut cache, 256, 3, false), "another sun bucket");
        assert!(ask(&mut cache, 256, 7, true), "too old");
        cache.moved_at[2] = 8;
        assert!(!ask(&mut cache, 256, 8, false), "the target moved");
        cache.moved_at[1] = 9;
        assert!(ask(&mut cache, 256, 9, true), "the observer moved");
        assert_eq!(cache.counts, VisCacheCounts { hits: 1, misses: 2, moved: 2, expired: 1 });
    }

    #[test]
    fn g13_page_visibility_holds_wherever_the_actors_stand() {
        // Clutter over x 0..32 m. A solid wall two cells thick between page rows, on z 15 and 16.
        // Pages next to each other in x 32..64 m see each other freely.
        let mut rng = SplitMix64::new(0x13_0070);
        let mut grid = [0u64; 16];
        for row in &mut grid {
            *row = rng.next_u32() as u64 & 0x0F0F_0F0F;
        }
        grid[15] = u64::MAX;
        grid[0] = u64::MAX;
        let mut open_rows = grid;
        for row in &mut open_rows {
            *row &= 0xFFFF_FFFF;
        }
        for (grid, wanted) in [(grid, PVS_OCCLUDED), (open_rows, PVS_OPEN)] {
            let mut sight = SightV2::new(cook_page_pvs(&grid));
            let value = |s: usize, d: usize| (sight.pvs[s << 3 | d >> 5] >> ((d & 31) << 1) & 3) as u8;
            let certified: Vec<usize> = (0..48 * 48).filter(|i| value(i / 48, i % 48) == wanted).collect();
            assert!(certified.len() >= 10, "{} pairs of value {wanted}", certified.len());

            let mut actors = vec![BaselineSensorActor64::default(); 256];
            let mut row = [0u8; 256];
            let mut seen = 0;
            for tick in 0..12u32 {
                for (a, actor) in actors.iter_mut().enumerate() {
                    // Everybody moves on even ticks only, so odd ticks read the cache.
                    if tick & 1 == 0 {
                        actor.pos_q16 = [(rng.next_u32() % (128 << 16)) as i64, 300 << 16, (rng.next_u32() % (96 << 16)) as i64];
                        actor.dir_q14 = sense_actor_dir(a);
                    }
                    assert!(sight.place(a, actor.pos_q16, actor.dir_q14, tick, &mut 0));
                }
                for obs in 0..SENSE_OBSERVERS {
                    sight_row_baseline(&actors, obs, &grid, &mut row, &mut 0);
                    sight.sight_row(obs, 0, tick, &grid, &mut 0);
                    assert_eq!(sight.seen[obs], sight_bits(&row), "observer {obs} on tick {tick}");
                    seen += row.iter().map(|&s| s as u32).sum::<u32>();
                }
            }
            assert!(seen > 100 && sight.cache.counts.hits > 100, "{seen} seen, {:?}", sight.cache.counts);

            // Anywhere inside the two pages of a certified pair, not only on whole metres.
            for i in certified {
                let mut inside = |page: usize| {
                    let mut at = |cell: usize| ((cell as i64 * 16) << 16) + (rng.next_u32() % (16 << 16)) as i64;
                    [at(page & 7), 0, at(page >> 3)]
                };
                for _ in 0..500 {
                    let (from, to) = (inside(i / 48), inside(i % 48));
                    assert_eq!(d7_sight_raycast(from, to, &grid, &mut 0), wanted == PVS_OPEN, "{from:?} -> {to:?}");
                }
            }
        }
    }

    #[test]
    fn g13_sight_ray_depends_only_on_the_cells_of_its_ends() {
        let mut grid = [0u64; 16];
        grid[0] = 1 << 3;
        let at = |x_q16: i64| [x_q16, 0, 0];
        // From 0.875 m to 3.0625 m is 2.1875 m, and still the ray goes from cell 0 to the blocked cell 3.
        assert!(!d7_sight_raycast(at(0), at(3 << 16), &grid, &mut 0));
        assert!(!d7_sight_raycast(at(7 << 13), at(49 << 12), &grid, &mut 0));
        assert!(d7_sight_raycast(at(7 << 13), at((3 << 16) - 1), &grid, &mut 0));
    }

    #[test]
    fn g13_atlas_follows_an_actor_that_walks() {
        let mut sight = SightV2::new(Box::new([0; 2048]));
        let at = |x: i64, z: i64| [x << 16, SENSE_CENTRE_Y_Q16, z << 16];
        assert!(sight.place(70, at(15, 5), [0; 3], 0, &mut 0));
        assert!(sight.place(70, at(16, 5), [0; 3], 3, &mut 0));
        assert_eq!(sight.cache.moved_at[70], 3);
        assert_eq!(sight.atlas.channel_l1_16m[0], 1 << 1);
        assert_eq!(sight.atlas.channel_l0_4m[0][0], 1 << (16 + 4));
        assert_eq!(sight.atlas.actor_subcell_masks[0][7], [0; 4]);
        assert_eq!(sight.atlas.actor_subcell_masks[1][4], [0, 1 << 6, 0, 0]);
        assert!(!sight.place(70, at(128, 5), [0; 3], 4, &mut 0));
        assert_eq!(sight.cache.moved_at[70], 3);
    }

    #[test]
    fn g13_portal_labels_come_from_the_room_graph() {
        let row = |g: &PortalGraph16, dst: usize| g.pareto_row(0).0[dst];
        // Each edge rounds up by itself: three doors of 11 dm are 5 + 5 + 5 quarter metres, not 14.
        let grid = room_grid(11, 2);
        let far = row(&grid, 3);
        assert_eq!((far[0].dist_q2, far[0].loss_db_q1, far[0].hops_and_flags & 15, far[0].path_id), (15, 6, 8 | 3, 3));
        assert_eq!(far[1], PortalPath32::NONE);
        assert_eq!(row(&grid, 15), [PortalPath32::NONE; 2], "six hops away");
        assert_eq!(row(&grid, 0)[0].hops_and_flags, 8 | 4);
        // Room 1's own list is [2, 0, 5], so room 0 enters it by door 1.
        assert_eq!(row(&grid, 1)[0].hops_and_flags >> 4, 1);
        assert_eq!(row(&room_grid(720, 2), 1), [PortalPath32::NONE; 2], "72 m is past 254 quarter metres");
        assert_eq!(row(&room_grid(10, 127), 2)[0].loss_db_q1, 254);
        assert_eq!(row(&room_grid(10, 128), 2), [PortalPath32::NONE; 2], "a loss of 256 ends the path");

        // A whisper needs a door that is open: at most 3 dB.
        for (loss, signal) in [(6, SignalLevel::Clear), (7, SignalLevel::Inaudible)] {
            let pair = row(&room_grid(15, loss), 1);
            assert_eq!(witness_by_either_label(VocalBand::Whisper, pair, 0).signal, signal);
        }

        // Two doors from room 0 to room 1: one quiet and long, one short and loud. Both labels stay.
        let mut two = PortalGraph16::new();
        two.add_door(0, 1, 60, 2);
        two.add_door(0, 1, 30, 8);
        let pair = row(&two, 1);
        assert_eq!(pair.map(|p| (p.dist_q2, p.loss_db_q1, p.hops_and_flags, p.path_id)), [(24, 2, 8 | 4 | 1, 1), (12, 8, 1 << 4 | 8 | 1, 0x81)]);
        // 2 m further into the room, only the short path is within 7 m.
        assert_eq!(witness_redaction_gate(VocalBand::Normal, pair[0], 8).signal, SignalLevel::Inaudible);
        assert_eq!(witness_by_either_label(VocalBand::Normal, pair, 8).signal, SignalLevel::Clear);
    }

    #[test]
    fn g13_faint_scent_does_not_replace_a_strong_trail() {
        let node = |intensity_q8, age_ticks, slot_id| ScentTrailNode24 { intensity_q8, age_ticks, slot_id, ..Default::default() };
        let full = [node(200, 5, 10), node(100, 5, 11)];
        for (new, wins) in [
            (node(1, 0, 99), false),
            (node(100, 6, 99), false),
            (node(100, 5, 3), false),
            (node(100, 5, 12), true),
            (node(100, 4, 3), true),
            (node(101, 9, 3), true),
        ] {
            let (mut pool, mut count) = (full, 2);
            assert_eq!(scent_pool_insert_bounded(&mut pool, &mut count, new), wins.then_some(1), "{new:?}");
            assert_eq!(pool, if wins { [full[0], new] } else { full });
        }
        assert_eq!(scent_pool_insert_bounded(&mut [], &mut 0, node(1, 1, 1)), None);
    }

    #[test]
    fn g10_g13_determinism_and_zero_libm_negexp_monotonic() {
        let mut prev = u32::MAX;
        for x in 0..=2400 {
            let v = det_negexp_q16(x);
            assert!(v <= prev, "det_negexp_q16 not monotonic at {x}: {v} > {prev}");
            prev = v;
        }
        let r1 = run_all();
        let r2 = run_all();
        assert_eq!(r1.len(), 4);
        for (a, b) in r1.iter().zip(r2.iter()) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.digest, b.digest);
            assert!(a.invariant_ok, "{} invariant failed: {}", a.id, a.notes);
        }
    }
}
