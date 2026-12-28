//! D15 five-plane CPU support bounds. No rendering or hardware-budget claim.
//! rustc --edition=2021 -O spatial_blocks.rs -o /tmp/spatial-blocks
//! Run without arguments to verify, with --bench for paired timings.
//! Both candidates test leaves four at a time, so --bench has two flat controls. The scalar
//! control includes the SIMD gain. The four-wide control isolates block culling.
//! Build with -O --test to exercise mask, scratch and rounding boundaries.
use std::{hint::black_box, time::Instant};

type V = [f32; 3];
type Leaf = [V; 2]; // decoded center, half-size
type Bounds = [V; 4]; // low/high center, largest/smallest half-size
type Plane = (V, f32); // normal, signed distance

#[derive(Copy, Clone)]
struct PreparedPlane {
    n: V,
    an: V,
    w: f32,
    aw: f32,
}

#[inline(always)]
fn prepare_plane((n, w): Plane) -> PreparedPlane {
    PreparedPlane {
        n,
        an: [n[0].abs(), n[1].abs(), n[2].abs()],
        w,
        aw: w.abs(),
    }
}

#[inline(always)]
fn dot(n: V, a: V) -> f32 {
    (n[0] * a[0] + n[1] * a[1]) + n[2] * a[2]
}

#[inline(always)]
fn support(x: f32, r: f32, w: f32, magnitude: f32) -> f32 {
    ((x + r) + w) + 1e-5 * ((magnitude + r) + w.abs())
}

#[inline(always)]
fn visible([p, h]: Leaf, view: &[Plane], mut active: u32) -> bool {
    while active != 0 {
        let i = active.trailing_zeros();
        active &= active - 1;
        let (n, w) = view[i as usize];
        let a = dot(n, p);
        if support(a, dot(n.map(f32::abs), h), w, a.abs()) < 0. {
            return false;
        }
    }
    true
}

#[inline(always)]
fn visible_prepared([p, h]: Leaf, planes: &[PreparedPlane], mut active: u32) -> bool {
    while active != 0 {
        let i = active.trailing_zeros();
        active &= active - 1;
        let pl = planes[i as usize];
        let a = dot(pl.n, p);
        let r = dot(pl.an, h);
        if ((a + r) + pl.w) + 1e-5 * ((a.abs() + r) + pl.aw) < 0. {
            return false;
        }
    }
    true
}

// Reference flat baseline (kept unchanged for honest paired benchmarking).
fn flat(rows: &[Leaf], view: &[Plane], out: &mut [u64]) {
    assert!(out.len() >= rows.len().div_ceil(64));
    // M6 uses five planes. Also handle an exactly full mask and never
    // discard a wider view's last planes by wrapping a variable shift.
    if view.len() > 32 {
        for (mask, part) in out.iter_mut().zip(rows.chunks(64)) {
            *mask = 0;
            for (rank, &row) in part.iter().enumerate() {
                let keep = view
                    .chunks(32)
                    .all(|planes| visible(row, planes, ((1u64 << planes.len()) - 1) as u32));
                *mask |= (keep as u64) << rank;
            }
        }
        return;
    }
    let active = ((1u64 << view.len()) - 1) as u32;
    for (mask, part) in out.iter_mut().zip(rows.chunks(64)) {
        *mask = 0;
        for (rank, &row) in part.iter().enumerate() {
            *mask |= (visible(row, view, active) as u64) << rank;
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod simd {
    use super::{Bounds, Leaf, PreparedPlane};
    use std::arch::aarch64::*;

    #[derive(Copy, Clone)]
    pub struct SimdPlane {
        pub nx: float32x4_t,
        pub ny: float32x4_t,
        pub nz: float32x4_t,
        pub anx: float32x4_t,
        pub any: float32x4_t,
        pub anz: float32x4_t,
        pub w: float32x4_t,
        pub aw: float32x4_t,
    }

    #[inline(always)]
    pub unsafe fn splat_plane(pl: PreparedPlane) -> SimdPlane {
        SimdPlane {
            nx: vdupq_n_f32(pl.n[0]),
            ny: vdupq_n_f32(pl.n[1]),
            nz: vdupq_n_f32(pl.n[2]),
            anx: vdupq_n_f32(pl.an[0]),
            any: vdupq_n_f32(pl.an[1]),
            anz: vdupq_n_f32(pl.an[2]),
            w: vdupq_n_f32(pl.w),
            aw: vdupq_n_f32(pl.aw),
        }
    }

    // Load 4 contiguous leaves (24 f32s) directly into SoA (px,py,pz,hx,hy,hz)
    // using 2x vld3q_f32 + 6x vuzp1q/vuzp2q_f32 with zero stack traffic.
    #[inline(always)]
    pub unsafe fn load4_contig(
        ptr: *const f32,
    ) -> (
        float32x4_t,
        float32x4_t,
        float32x4_t,
        float32x4_t,
        float32x4_t,
        float32x4_t,
    ) {
        let a = vld3q_f32(ptr);
        let b = vld3q_f32(ptr.add(12));
        let px = vuzp1q_f32(a.0, b.0);
        let hx = vuzp2q_f32(a.0, b.0);
        let py = vuzp1q_f32(a.1, b.1);
        let hy = vuzp2q_f32(a.1, b.1);
        let pz = vuzp1q_f32(a.2, b.2);
        let hz = vuzp2q_f32(a.2, b.2);
        (px, py, pz, hx, hy, hz)
    }

    #[inline(always)]
    pub unsafe fn eval4_soa(
        px: float32x4_t,
        py: float32x4_t,
        pz: float32x4_t,
        hx: float32x4_t,
        hy: float32x4_t,
        hz: float32x4_t,
        planes: &[SimdPlane],
        mut active: u32,
    ) -> u64 {
        let veps = vdupq_n_f32(1e-5);
        let vzero = vdupq_n_f32(0.0);
        let mut keep = vdupq_n_u32(u32::MAX);

        while active != 0 {
            let i = active.trailing_zeros() as usize;
            active &= active - 1;
            let pl = *planes.get_unchecked(i);
            // Strictly unfused mul + add matching scalar ((n0*p0 + n1*p1) + n2*p2).
            let a = vaddq_f32(
                vaddq_f32(vmulq_f32(pl.nx, px), vmulq_f32(pl.ny, py)),
                vmulq_f32(pl.nz, pz),
            );
            let r = vaddq_f32(
                vaddq_f32(vmulq_f32(pl.anx, hx), vmulq_f32(pl.any, hy)),
                vmulq_f32(pl.anz, hz),
            );
            let base = vaddq_f32(vaddq_f32(a, r), pl.w);
            let mag = vaddq_f32(vaddq_f32(vabsq_f32(a), r), pl.aw);
            let s = vaddq_f32(base, vmulq_f32(veps, mag));
            keep = vbicq_u32(keep, vcltq_f32(s, vzero));
            if active != 0 && vmaxvq_u32(keep) == 0 {
                return 0;
            }
        }
        let lane_bits: [u32; 4] = [1, 2, 4, 8];
        vaddvq_u32(vandq_u32(keep, vld1q_u32(lane_bits.as_ptr()))) as u64
    }

    #[inline(always)]
    pub unsafe fn test4_contig(slice: &[Leaf], offset: usize, planes: &[SimdPlane], active: u32) -> u64 {
        let ptr = slice.as_ptr().add(offset) as *const f32;
        let (px, py, pz, hx, hy, hz) = load4_contig(ptr);
        eval4_soa(px, py, pz, hx, hy, hz, planes, active)
    }

    #[inline(always)]
    pub unsafe fn test4_strided2(slice: &[Leaf], offset: usize, planes: &[SimdPlane], active: u32) -> u64 {
        let l0 = *slice.get_unchecked(offset);
        let l1 = *slice.get_unchecked(offset + 2);
        let l2 = *slice.get_unchecked(offset + 4);
        let l3 = *slice.get_unchecked(offset + 6);
        let px = vld1q_f32([l0[0][0], l1[0][0], l2[0][0], l3[0][0]].as_ptr());
        let py = vld1q_f32([l0[0][1], l1[0][1], l2[0][1], l3[0][1]].as_ptr());
        let pz = vld1q_f32([l0[0][2], l1[0][2], l2[0][2], l3[0][2]].as_ptr());
        let hx = vld1q_f32([l0[1][0], l1[1][0], l2[1][0], l3[1][0]].as_ptr());
        let hy = vld1q_f32([l0[1][1], l1[1][1], l2[1][1], l3[1][1]].as_ptr());
        let hz = vld1q_f32([l0[1][2], l1[1][2], l2[1][2], l3[1][2]].as_ptr());
        eval4_soa(px, py, pz, hx, hy, hz, planes, active)
    }

    // Vectorized refit for a contiguous 32-leaf block (8x 4-leaf SoA loads).
    #[inline(always)]
    pub unsafe fn refit_block32_contig(slice: &[Leaf]) -> Option<Bounds> {
        debug_assert_eq!(slice.len(), 32);
        let ptr = slice.as_ptr() as *const f32;
        let exp_mask = vdupq_n_u32(0x7F80_0000);
        let vzero = vdupq_n_f32(0.0);
        let (mut lox, mut loy, mut loz, mut maxhx, mut maxhy, mut maxhz) = load4_contig(ptr);
        let (mut hix, mut hiy, mut hiz) = (lox, loy, loz);
        let (mut minhx, mut minhy, mut minhz) = (maxhx, maxhy, maxhz);

        let mut bad = vceqq_u32(vandq_u32(vreinterpretq_u32_f32(lox), exp_mask), exp_mask);
        bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(loy), exp_mask), exp_mask));
        bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(loz), exp_mask), exp_mask));
        bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(maxhx), exp_mask), exp_mask));
        bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(maxhy), exp_mask), exp_mask));
        bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(maxhz), exp_mask), exp_mask));
        bad = vorrq_u32(bad, vcltq_f32(maxhx, vzero));
        bad = vorrq_u32(bad, vcltq_f32(maxhy, vzero));
        bad = vorrq_u32(bad, vcltq_f32(maxhz, vzero));

        for chunk in 1..8 {
            let (px, py, pz, hx, hy, hz) = load4_contig(ptr.add(chunk * 24));
            bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(px), exp_mask), exp_mask));
            bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(py), exp_mask), exp_mask));
            bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(pz), exp_mask), exp_mask));
            bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(hx), exp_mask), exp_mask));
            bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(hy), exp_mask), exp_mask));
            bad = vorrq_u32(bad, vceqq_u32(vandq_u32(vreinterpretq_u32_f32(hz), exp_mask), exp_mask));
            bad = vorrq_u32(bad, vcltq_f32(hx, vzero));
            bad = vorrq_u32(bad, vcltq_f32(hy, vzero));
            bad = vorrq_u32(bad, vcltq_f32(hz, vzero));

            lox = vminq_f32(lox, px);
            loy = vminq_f32(loy, py);
            loz = vminq_f32(loz, pz);
            hix = vmaxq_f32(hix, px);
            hiy = vmaxq_f32(hiy, py);
            hiz = vmaxq_f32(hiz, pz);
            maxhx = vmaxq_f32(maxhx, hx);
            maxhy = vmaxq_f32(maxhy, hy);
            maxhz = vmaxq_f32(maxhz, hz);
            minhx = vminq_f32(minhx, hx);
            minhy = vminq_f32(minhy, hy);
            minhz = vminq_f32(minhz, hz);
        }
        if vmaxvq_u32(bad) != 0 {
            return None;
        }
        Some([
            [vminvq_f32(lox), vminvq_f32(loy), vminvq_f32(loz)],
            [vmaxvq_f32(hix), vmaxvq_f32(hiy), vmaxvq_f32(hiz)],
            [vmaxvq_f32(maxhx), vmaxvq_f32(maxhy), vmaxvq_f32(maxhz)],
            [vminvq_f32(minhx), vminvq_f32(minhy), vminvq_f32(minhz)],
        ])
    }

    // Vectorized 4-block frustum plane classification (4 Bounds tested simultaneously).
    // Returns [Option<u32>; 4]: None = fully rejected, Some(0) = fully accepted,
    // Some(mask) = active straddling planes.
    #[inline(always)]
    pub unsafe fn classify4(bounds: &[Bounds; 4], planes: &[SimdPlane]) -> [Option<u32>; 4] {
        let lox = vld1q_f32([bounds[0][0][0], bounds[1][0][0], bounds[2][0][0], bounds[3][0][0]].as_ptr());
        let loy = vld1q_f32([bounds[0][0][1], bounds[1][0][1], bounds[2][0][1], bounds[3][0][1]].as_ptr());
        let loz = vld1q_f32([bounds[0][0][2], bounds[1][0][2], bounds[2][0][2], bounds[3][0][2]].as_ptr());
        let hix = vld1q_f32([bounds[0][1][0], bounds[1][1][0], bounds[2][1][0], bounds[3][1][0]].as_ptr());
        let hiy = vld1q_f32([bounds[0][1][1], bounds[1][1][1], bounds[2][1][1], bounds[3][1][1]].as_ptr());
        let hiz = vld1q_f32([bounds[0][1][2], bounds[1][1][2], bounds[2][1][2], bounds[3][1][2]].as_ptr());
        let lgx = vld1q_f32([bounds[0][2][0], bounds[1][2][0], bounds[2][2][0], bounds[3][2][0]].as_ptr());
        let lgy = vld1q_f32([bounds[0][2][1], bounds[1][2][1], bounds[2][2][1], bounds[3][2][1]].as_ptr());
        let lgz = vld1q_f32([bounds[0][2][2], bounds[1][2][2], bounds[2][2][2], bounds[3][2][2]].as_ptr());
        let smx = vld1q_f32([bounds[0][3][0], bounds[1][3][0], bounds[2][3][0], bounds[3][3][0]].as_ptr());
        let smy = vld1q_f32([bounds[0][3][1], bounds[1][3][1], bounds[2][3][1], bounds[3][3][1]].as_ptr());
        let smz = vld1q_f32([bounds[0][3][2], bounds[1][3][2], bounds[2][3][2], bounds[3][3][2]].as_ptr());

        let veps = vdupq_n_f32(1e-5);
        let vzero = vdupq_n_f32(0.0);
        let exp_mask = vdupq_n_u32(0x7F80_0000);
        let mut active = vdupq_n_u32(0);
        let mut alive = vdupq_n_u32(u32::MAX);

        for (i, pl) in planes.iter().enumerate() {
            let nx_pos = vcgeq_f32(pl.nx, vzero);
            let ny_pos = vcgeq_f32(pl.ny, vzero);
            let nz_pos = vcgeq_f32(pl.nz, vzero);

            let bx = vbslq_f32(nx_pos, lox, hix);
            let by = vbslq_f32(ny_pos, loy, hiy);
            let bz = vbslq_f32(nz_pos, loz, hiz);
            let tx = vbslq_f32(nx_pos, hix, lox);
            let ty = vbslq_f32(ny_pos, hiy, loy);
            let tz = vbslq_f32(nz_pos, hiz, loz);

            let a = vaddq_f32(
                vaddq_f32(vmulq_f32(pl.nx, bx), vmulq_f32(pl.ny, by)),
                vmulq_f32(pl.nz, bz),
            );
            let b = vaddq_f32(
                vaddq_f32(vmulq_f32(pl.nx, tx), vmulq_f32(pl.ny, ty)),
                vmulq_f32(pl.nz, tz),
            );
            let r_max = vaddq_f32(
                vaddq_f32(vmulq_f32(pl.anx, lgx), vmulq_f32(pl.any, lgy)),
                vmulq_f32(pl.anz, lgz),
            );
            let abs_a = vabsq_f32(a);
            let abs_b = vabsq_f32(b);
            let max_abs = vmaxnmq_f32(abs_a, abs_b);
            let upper = vaddq_f32(
                vaddq_f32(vaddq_f32(b, r_max), pl.w),
                vmulq_f32(veps, vaddq_f32(vaddq_f32(max_abs, r_max), pl.aw)),
            );
            let nonfin_ua = vorrq_u32(
                vceqq_u32(vandq_u32(vreinterpretq_u32_f32(upper), exp_mask), exp_mask),
                vceqq_u32(vandq_u32(vreinterpretq_u32_f32(a), exp_mask), exp_mask),
            );
            let reject = vbicq_u32(vcltq_f32(upper, vzero), nonfin_ua);
            alive = vbicq_u32(alive, reject);

            let crosses = vandq_u32(vcleq_f32(a, vzero), vcgeq_f32(b, vzero));
            let min_abs = vbslq_f32(crosses, vzero, vminnmq_f32(abs_a, abs_b));
            let r_min = vaddq_f32(
                vaddq_f32(vmulq_f32(pl.anx, smx), vmulq_f32(pl.any, smy)),
                vmulq_f32(pl.anz, smz),
            );
            let lower = vaddq_f32(
                vaddq_f32(vaddq_f32(a, r_min), pl.w),
                vmulq_f32(veps, vaddq_f32(vaddq_f32(min_abs, r_min), pl.aw)),
            );
            let nonfin_l = vceqq_u32(vandq_u32(vreinterpretq_u32_f32(lower), exp_mask), exp_mask);
            let need = vorrq_u32(nonfin_ua, vorrq_u32(vcltq_f32(lower, vzero), nonfin_l));
            active = vorrq_u32(active, vandq_u32(need, vdupq_n_u32(1u32 << i)));

            if vmaxvq_u32(alive) == 0 {
                return [None; 4];
            }
        }
        let mut act = [0u32; 4];
        let mut alv = [0u32; 4];
        vst1q_u32(act.as_mut_ptr(), active);
        vst1q_u32(alv.as_mut_ptr(), alive);
        [
            (alv[0] != 0).then_some(act[0]),
            (alv[1] != 0).then_some(act[1]),
            (alv[2] != 0).then_some(act[2]),
            (alv[3] != 0).then_some(act[3]),
        ]
    }
}

#[cfg(target_arch = "x86_64")]
mod simd {
    use super::{Leaf, PreparedPlane};
    use std::arch::x86_64::*;

    #[derive(Copy, Clone)]
    pub struct SimdPlane {
        pub nx: __m128,
        pub ny: __m128,
        pub nz: __m128,
        pub anx: __m128,
        pub any: __m128,
        pub anz: __m128,
        pub w: __m128,
        pub aw: __m128,
    }

    #[inline(always)]
    pub unsafe fn splat_plane(pl: PreparedPlane) -> SimdPlane {
        SimdPlane {
            nx: _mm_set1_ps(pl.n[0]),
            ny: _mm_set1_ps(pl.n[1]),
            nz: _mm_set1_ps(pl.n[2]),
            anx: _mm_set1_ps(pl.an[0]),
            any: _mm_set1_ps(pl.an[1]),
            anz: _mm_set1_ps(pl.an[2]),
            w: _mm_set1_ps(pl.w),
            aw: _mm_set1_ps(pl.aw),
        }
    }

    #[inline(always)]
    unsafe fn eval4_soa(
        px: __m128,
        py: __m128,
        pz: __m128,
        hx: __m128,
        hy: __m128,
        hz: __m128,
        planes: &[SimdPlane],
        mut active: u32,
    ) -> u64 {
        let veps = _mm_set1_ps(1e-5);
        let vzero = _mm_setzero_ps();
        let sign_mask = _mm_castsi128_ps(_mm_set1_epi32(0x7FFF_FFFFu32 as i32));
        let mut keep = _mm_castsi128_ps(_mm_set1_epi32(-1));

        while active != 0 {
            let i = active.trailing_zeros() as usize;
            active &= active - 1;
            let pl = *planes.get_unchecked(i);
            let a = _mm_add_ps(
                _mm_add_ps(_mm_mul_ps(pl.nx, px), _mm_mul_ps(pl.ny, py)),
                _mm_mul_ps(pl.nz, pz),
            );
            let r = _mm_add_ps(
                _mm_add_ps(_mm_mul_ps(pl.anx, hx), _mm_mul_ps(pl.any, hy)),
                _mm_mul_ps(pl.anz, hz),
            );
            let base = _mm_add_ps(_mm_add_ps(a, r), pl.w);
            let abs_a = _mm_and_ps(a, sign_mask);
            let mag = _mm_add_ps(_mm_add_ps(abs_a, r), pl.aw);
            let s = _mm_add_ps(base, _mm_mul_ps(veps, mag));
            keep = _mm_andnot_ps(_mm_cmplt_ps(s, vzero), keep);
            if active != 0 && _mm_movemask_ps(keep) == 0 {
                return 0;
            }
        }
        _mm_movemask_ps(keep) as u64
    }

    #[inline(always)]
    pub unsafe fn test4_contig(slice: &[Leaf], offset: usize, planes: &[SimdPlane], active: u32) -> u64 {
        let l0 = *slice.get_unchecked(offset);
        let l1 = *slice.get_unchecked(offset + 1);
        let l2 = *slice.get_unchecked(offset + 2);
        let l3 = *slice.get_unchecked(offset + 3);
        let px = _mm_set_ps(l3[0][0], l2[0][0], l1[0][0], l0[0][0]);
        let py = _mm_set_ps(l3[0][1], l2[0][1], l1[0][1], l0[0][1]);
        let pz = _mm_set_ps(l3[0][2], l2[0][2], l1[0][2], l0[0][2]);
        let hx = _mm_set_ps(l3[1][0], l2[1][0], l1[1][0], l0[1][0]);
        let hy = _mm_set_ps(l3[1][1], l2[1][1], l1[1][1], l0[1][1]);
        let hz = _mm_set_ps(l3[1][2], l2[1][2], l1[1][2], l0[1][2]);
        eval4_soa(px, py, pz, hx, hy, hz, planes, active)
    }

    #[inline(always)]
    pub unsafe fn test4_strided2(slice: &[Leaf], offset: usize, planes: &[SimdPlane], active: u32) -> u64 {
        let l0 = *slice.get_unchecked(offset);
        let l1 = *slice.get_unchecked(offset + 2);
        let l2 = *slice.get_unchecked(offset + 4);
        let l3 = *slice.get_unchecked(offset + 6);
        let px = _mm_set_ps(l3[0][0], l2[0][0], l1[0][0], l0[0][0]);
        let py = _mm_set_ps(l3[0][1], l2[0][1], l1[0][1], l0[0][1]);
        let pz = _mm_set_ps(l3[0][2], l2[0][2], l1[0][2], l0[0][2]);
        let hx = _mm_set_ps(l3[1][0], l2[1][0], l1[1][0], l0[1][0]);
        let hy = _mm_set_ps(l3[1][1], l2[1][1], l1[1][1], l0[1][1]);
        let hz = _mm_set_ps(l3[1][2], l2[1][2], l1[1][2], l0[1][2]);
        eval4_soa(px, py, pz, hx, hy, hz, planes, active)
    }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
mod simd {
    use super::{visible_prepared, Leaf, PreparedPlane};
    pub type SimdPlane = PreparedPlane;
    #[inline(always)]
    pub unsafe fn splat_plane(pl: PreparedPlane) -> SimdPlane {
        pl
    }
    #[inline(always)]
    pub unsafe fn test4_contig(slice: &[Leaf], offset: usize, planes: &[SimdPlane], active: u32) -> u64 {
        let mut bits = 0u64;
        for k in 0..4 {
            bits |= (visible_prepared(slice[offset + k], planes, active) as u64) << k;
        }
        bits
    }
    #[inline(always)]
    pub unsafe fn test4_strided2(slice: &[Leaf], offset: usize, planes: &[SimdPlane], active: u32) -> u64 {
        let mut bits = 0u64;
        for k in 0..4 {
            bits |= (visible_prepared(slice[offset + 2 * k], planes, active) as u64) << k;
        }
        bits
    }
}

// Fast 4-wide SoA direct pass for 1-view queries (zero refit/block-build tax!).
fn cull_direct_simd(rows: &[Leaf], view: &[Plane], out: &mut [u64]) {
    assert!(out.len() >= rows.len().div_ceil(64));
    if view.len() > 32 {
        return flat(rows, view, out);
    }
    if view.is_empty() {
        for (mask, part) in out.iter_mut().zip(rows.chunks(64)) {
            *mask = u64::MAX >> (64 - part.len());
        }
        return;
    }
    let zero_pl = PreparedPlane {
        n: [0.; 3],
        an: [0.; 3],
        w: 0.,
        aw: 0.,
    };
    let mut pbuf = [zero_pl; 32];
    let mut sbuf = [unsafe { simd::splat_plane(zero_pl) }; 32];
    for (i, &pl) in view.iter().enumerate() {
        let pp = prepare_plane(pl);
        pbuf[i] = pp;
        sbuf[i] = unsafe { simd::splat_plane(pp) };
    }
    let planes = &pbuf[..view.len()];
    let splanes = &sbuf[..view.len()];
    let active = ((1u64 << view.len()) - 1) as u32;
    for (mask, part) in out.iter_mut().zip(rows.chunks(64)) {
        let mut bits = 0u64;
        let mut i = 0usize;
        while i + 4 <= part.len() {
            let m = unsafe { simd::test4_contig(part, i, splanes, active) };
            bits |= m << i;
            i += 4;
        }
        while i < part.len() {
            bits |= (visible_prepared(part[i], planes, active) as u64) << i;
            i += 1;
        }
        *mask = bits;
    }
}

#[inline(always)]
fn alternating(part: &[Leaf]) -> bool {
    part.len() > 32
        && (0..3).any(|k| {
            let [a, b, c, d] = [0, 1, 2, 3].map(|i| part[i][0][k]);
            (a - b).abs() > 8. * (1f32.max((a - c).abs()).max((b - d).abs()))
        })
}

fn refit<const ADAPT: bool>(rows: &[Leaf], cache: &mut [Bounds], flags: &mut [u64]) -> bool {
    if cache.len() < rows.len().div_ceil(32) || ADAPT && flags.len() < rows.len().div_ceil(4096) {
        return false;
    }
    flags.fill(0);
    for (pair, part) in rows.chunks(64).enumerate() {
        let split = ADAPT && alternating(part);
        if split {
            flags[pair / 64] |= 1 << (pair % 64);
        }
        for sub in 0..(part.len() + 31) / 32 {
            let start = if split { sub } else { 32 * sub };
            let step = 1 + split as usize;
            let end = part.len().min(start + 32 * step);
            #[cfg(target_arch = "aarch64")]
            if !split && end - start == 32 {
                let Some(b) = (unsafe { simd::refit_block32_contig(&part[start..end]) }) else {
                    return false;
                };
                cache[2 * pair + sub] = b;
                continue;
            }
            let [p0, h0] = part[start];
            let mut bad = false;
            for k in 0..3 {
                bad |= !p0[k].is_finite() || !h0[k].is_finite() || h0[k] < 0.;
            }
            if bad {
                return false;
            }
            let (mut lo, mut hi, mut largest, mut smallest) = (p0, p0, h0, h0);
            let mut i = start + step;
            while i < end {
                let [p, h] = part[i];
                for k in 0..3 {
                    if !p[k].is_finite() || !h[k].is_finite() || h[k] < 0. {
                        return false;
                    }
                    if p[k] < lo[k] {
                        lo[k] = p[k];
                    }
                    if p[k] > hi[k] {
                        hi[k] = p[k];
                    }
                    if h[k] > largest[k] {
                        largest[k] = h[k];
                    }
                    if h[k] < smallest[k] {
                        smallest[k] = h[k];
                    }
                }
                i += step;
            }
            cache[2 * pair + sub] = [lo, hi, largest, smallest];
        }
    }
    true
}

// Frustum plane `in_mask` propagation:
// returns None on full rejection, Some(0) on full acceptance, or Some(active_mask)
// containing only straddling planes that still need leaf evaluation.
#[inline(always)]
fn classify_prepared([lo, hi, largest, smallest]: Bounds, planes: &[PreparedPlane]) -> Option<u32> {
    let mut active = 0u32;
    for (i, pl) in planes.iter().enumerate() {
        let n = pl.n;
        let bottom = [
            if n[0] >= 0. { lo[0] } else { hi[0] },
            if n[1] >= 0. { lo[1] } else { hi[1] },
            if n[2] >= 0. { lo[2] } else { hi[2] },
        ];
        let top = [
            if n[0] >= 0. { hi[0] } else { lo[0] },
            if n[1] >= 0. { hi[1] } else { lo[1] },
            if n[2] >= 0. { hi[2] } else { lo[2] },
        ];
        let a = dot(n, bottom);
        let b = dot(n, top);
        let r_max = dot(pl.an, largest);
        let upper = ((b + r_max) + pl.w) + 1e-5 * ((a.abs().max(b.abs()) + r_max) + pl.aw);
        if !upper.is_finite() || !a.is_finite() {
            active |= 1 << i;
            continue;
        }
        if upper < 0. {
            return None;
        }
        let min_abs = if a <= 0. && b >= 0. {
            0.
        } else {
            a.abs().min(b.abs())
        };
        let r_min = dot(pl.an, smallest);
        let lower = ((a + r_min) + pl.w) + 1e-5 * ((min_abs + r_min) + pl.aw);
        if lower < 0. || !lower.is_finite() {
            active |= 1 << i;
        }
    }
    Some(active)
}

#[inline(always)]
fn spread_even_bits4(m: u64) -> u64 {
    (m & 1) | ((m & 2) << 1) | ((m & 4) << 2) | ((m & 8) << 3)
}

#[inline(always)]
fn eval_subblock(
    part: &[Leaf],
    split: bool,
    sub: usize,
    active: u32,
    planes: &[PreparedPlane],
    splanes: &[simd::SimdPlane],
) -> u64 {
    let start = if split { sub } else { 32 * sub };
    if active == 0 {
        let pattern = if split {
            0x5555_5555_5555_5555
        } else {
            0xffff_ffffu64
        };
        return pattern << start;
    }
    let mut mask = 0u64;
    if !split {
        let end = part.len().min(start + 32);
        let mut i = start;
        while i + 4 <= end {
            let m = unsafe { simd::test4_contig(part, i, splanes, active) };
            mask |= m << i;
            i += 4;
        }
        while i < end {
            mask |= (visible_prepared(part[i], planes, active) as u64) << i;
            i += 1;
        }
    } else {
        let end = part.len().min(start + 64);
        let mut i = start;
        while i + 6 < end {
            let m = unsafe { simd::test4_strided2(part, i, splanes, active) };
            mask |= spread_even_bits4(m) << i;
            i += 8;
        }
        while i < end {
            mask |= (visible_prepared(part[i], planes, active) as u64) << i;
            i += 2;
        }
    }
    mask
}

fn cull<const ADAPT: bool>(
    rows: &[Leaf],
    view: &[Plane],
    cache: &[Bounds],
    flags: &[u64],
    out: &mut [u64],
) {
    if view.len() > 32 {
        return flat(rows, view, out);
    }
    assert!(out.len() >= rows.len().div_ceil(64));
    let zero_pl = PreparedPlane {
        n: [0.; 3],
        an: [0.; 3],
        w: 0.,
        aw: 0.,
    };
    let mut pbuf = [zero_pl; 32];
    let mut sbuf = [unsafe { simd::splat_plane(zero_pl) }; 32];
    for (i, &pl) in view.iter().enumerate() {
        let pp = prepare_plane(pl);
        pbuf[i] = pp;
        sbuf[i] = unsafe { simd::splat_plane(pp) };
    }
    let planes = &pbuf[..view.len()];
    let splanes = &sbuf[..view.len()];

    let full_pairs = rows.len() / 64;
    let mut pair = 0usize;

    // 4-block (2-pair = 128-leaf) vectorized classify4 path on ARM64 ASIMD.
    #[cfg(target_arch = "aarch64")]
    while pair + 2 <= full_pairs {
        let b4 = [
            cache[2 * pair],
            cache[2 * pair + 1],
            cache[2 * pair + 2],
            cache[2 * pair + 3],
        ];
        let cls = unsafe { simd::classify4(&b4, splanes) };
        for p_off in 0..2 {
            let cur_pair = pair + p_off;
            let part = &rows[cur_pair * 64..(cur_pair + 1) * 64];
            let split = ADAPT && flags[cur_pair / 64] & (1 << (cur_pair % 64)) != 0;
            let mut mask = 0u64;
            if let Some(active) = cls[2 * p_off] {
                mask |= eval_subblock(part, split, 0, active, planes, splanes);
            }
            if let Some(active) = cls[2 * p_off + 1] {
                mask |= eval_subblock(part, split, 1, active, planes, splanes);
            }
            out[cur_pair] = mask;
        }
        pair += 2;
    }

    while pair * 64 < rows.len() {
        let part = &rows[pair * 64..(pair * 64 + 64).min(rows.len())];
        let split = ADAPT && flags[pair / 64] & (1 << (pair % 64)) != 0;
        let mut mask = 0u64;
        for sub in 0..(part.len() + 31) / 32 {
            let Some(active) = classify_prepared(cache[2 * pair + sub], planes) else {
                continue;
            };
            mask |= eval_subblock(part, split, sub, active, planes, splanes);
        }
        out[pair] = mask & (u64::MAX >> (64 - part.len()));
        pair += 1;
    }
}

fn execute<const ADAPT: bool>(
    rows: &[Leaf],
    views: &[Vec<Plane>],
    cache: &mut [Bounds],
    flags: &mut [u64],
    out: &mut [u64],
) {
    // Direct 1-view fast path: avoids refit() block-build overhead when a single
    // view is evaluated (eliminates shuffled 1v and alternating 1v regressions).
    if views.len() == 1 {
        cull_direct_simd(rows, black_box(&views[0]), black_box(out));
        return;
    }
    let valid = refit::<ADAPT>(rows, cache, flags);
    for view in views {
        if valid {
            cull::<ADAPT>(rows, black_box(view), cache, flags, black_box(out));
        } else {
            cull_direct_simd(rows, black_box(view), black_box(out));
        }
    }
}

fn main() {
    assert_eq!(std::mem::size_of::<Bounds>(), 48);
    let mut seed = 9317u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    let mut cache = vec![[[0.; 3]; 4]; 196];
    let mut flags = [0; 2];
    let mut out = [0; 98];
    let mut reference = [0; 98];
    let camera = [
        ([0.8, 0., 0.6], 0.),
        ([-0.8, 0., 0.6], 0.),
        ([0., 0.8, 0.6], 0.),
        ([0., -0.8, 0.6], 0.),
        ([0., 0., 1.], -1.),
    ];
    let cut = [([1., 0., 0.], 0.)];
    let mut forest = Vec::new();
    for z0 in (0..63).step_by(4) {
        for x0 in (0..100).step_by(8) {
            for z in z0..(z0 + 4).min(63) {
                for x in x0..(x0 + 8).min(100) {
                    if z * 100 + x < 6250 {
                        forest.push([
                            [
                                (x as f32 - 50.) * 16.,
                                rand() as f32 / 536870912. - 4.,
                                z as f32 * 16. + 72.,
                            ],
                            [11., 15., 11.],
                        ]);
                    }
                }
            }
        }
    }
    let weave: Vec<_> = (0..3125)
        .flat_map(|i| [forest[i], forest[3125 + i]])
        .collect();
    let alternating: Vec<_> = (0..6250)
        .map(|i| [[if i % 2 == 0 { -100. } else { 100. }, 0., 0.], [1.; 3]])
        .collect();
    let mut shuffle = forest.clone();
    for i in (1..shuffle.len()).rev() {
        shuffle.swap(i, rand() as usize % (i + 1));
    }
    for n in 1..=130 {
        let mut rows = alternating[..n].to_vec();
        for j in 0..32 {
            let i = rand() as usize % n;
            rows[i][0][0] = rand() as i32 as f32 / 1048576.;
            if j == 30 {
                rows[i][1][1] = f32::MAX;
            }
            if j == 31 {
                rows[i][0][0] = f32::NAN;
            }
            let planes: [Plane; 5] = std::array::from_fn(|_| {
                (
                    std::array::from_fn(|_| rand() as i32 as f32 / 2147483648.),
                    rand() as i32 as f32 / 1073741824.,
                )
            });
            let len = (n + 63) / 64;
            flat(&rows, &planes, &mut reference);
            let view = [planes.to_vec()];
            execute::<false>(&rows, &view, &mut cache, &mut flags, &mut out);
            assert_eq!(out[..len], reference[..len]);
            execute::<true>(&rows, &view, &mut cache, &mut flags, &mut out);
            assert_eq!(out[..len], reference[..len]);
        }
    }
    println!("D15 passed 4160 view/size comparisons including uneven final masks");
    let timed = std::env::args().any(|arg| arg == "--bench");
    for (name, rows, view) in [
        ("ordered", &forest, &camera[..]),
        ("shuffled", &shuffle, &camera[..]),
        ("two-stream", &weave, &camera[..]),
        ("alternating", &alternating, &cut[..]),
    ] {
        let cameras: Vec<Vec<Plane>> = (0..32)
            .map(|frame| {
                let dx = frame as f32 * 4.;
                view.iter().map(|&(n, w)| (n, w - n[0] * dx)).collect()
            })
            .collect();
        // Verify both methods at every camera, including intermediate
        // masks overwritten inside the timed multi-view trace.
        assert!(refit::<false>(rows, &mut cache, &mut flags));
        for camera in &cameras {
            flat(rows, camera, &mut reference);
            cull_direct_simd(rows, camera, &mut out);
            assert_eq!(out, reference);
            cull::<false>(rows, camera, &cache, &flags, &mut out);
            assert_eq!(out, reference);
        }
        assert!(refit::<true>(rows, &mut cache, &mut flags));
        for camera in &cameras {
            flat(rows, camera, &mut reference);
            cull::<true>(rows, camera, &cache, &flags, &mut out);
            assert_eq!(out, reference);
        }
        for views in [1, 32] {
            let trace = &cameras[..views];
            flat(rows, &trace[views - 1], &mut reference);
            let mut times = [[0.; 4]; 11];
            let samples = if timed { 11 } else { 1 };
            for pass in 0..samples {
                for j in 0..4 {
                    let k = (pass + j) % 4;
                    let start = Instant::now();
                    match k {
                        0 => {
                            for camera in trace {
                                flat(rows, black_box(camera), black_box(&mut out));
                            }
                        }
                        1 => {
                            for camera in trace {
                                cull_direct_simd(rows, black_box(camera), black_box(&mut out));
                            }
                        }
                        2 => execute::<false>(rows, trace, &mut cache, &mut flags, &mut out),
                        _ => execute::<true>(rows, trace, &mut cache, &mut flags, &mut out),
                    }
                    times[pass][k] = start.elapsed().as_secs_f64() * 1e6;
                    assert_eq!(out, reference);
                }
            }
            if timed {
                let median = |mut x: [f64; 11]| {
                    x.sort_by(f64::total_cmp);
                    x[5]
                };
                let us = [0, 1, 2, 3].map(|k| median(times.map(|r| r[k])));
                println!(
                    "{name} {views} views scalar flat/SIMD flat/blocked/adaptive us {us:.2?}, paired reduction vs scalar flat {:.1}%, vs SIMD flat {:.1}%",
                    median(times.map(|r| 100. * (1. - r[3] / r[0]))),
                    median(times.map(|r| 100. * (1. - r[3] / r[1])))
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Direct M6 predicate, no active mask, chunk culling or support helper.
    fn verify(rows: &[Leaf], view: Vec<Plane>) {
        let mut expected = vec![0u64; rows.len().div_ceil(64)];
        for (i, &[p, h]) in rows.iter().enumerate() {
            let outside = view.iter().any(|&(n, w)| {
                let a = dot(n, p);
                let r = dot(n.map(f32::abs), h);
                let slack = 1e-5 * (a.abs() + r + w.abs());
                a + r + w + slack < 0.
            });
            expected[i / 64] |= u64::from(!outside) << (i % 64);
        }
        let mut out = vec![u64::MAX; expected.len()];
        let mut cache = vec![[[0.; 3]; 4]; rows.len().div_ceil(32)];
        let mut flags = vec![0; rows.len().div_ceil(4096)];
        flat(rows, &view, &mut out);
        assert_eq!(out, expected);
        out.fill(u64::MAX);
        cull_direct_simd(rows, &view, &mut out);
        assert_eq!(out, expected);
        let views = [view.clone()];
        out.fill(u64::MAX);
        execute::<false>(rows, &views, &mut cache, &mut flags, &mut out);
        assert_eq!(out, expected);
        out.fill(u64::MAX);
        execute::<true>(rows, &views, &mut cache, &mut flags, &mut out);
        assert_eq!(out, expected);
        // Also exercise the multi-view refit+cull path directly (including >=128-leaf classify4).
        let two_views = [view.clone(), view];
        out.fill(u64::MAX);
        execute::<false>(rows, &two_views, &mut cache, &mut flags, &mut out);
        assert_eq!(out, expected);
        out.fill(u64::MAX);
        execute::<true>(rows, &two_views, &mut cache, &mut flags, &mut out);
        assert_eq!(out, expected);
    }

    #[test]
    fn full_and_overwide_masks_keep_every_plane() {
        let rows: [Leaf; 131] =
            std::array::from_fn(|i| [[if i % 2 == 0 { -100. } else { 100. }, 0., 0.], [1.; 3]]);
        for count in [0, 1, 5, 31, 32, 33, 64, 65] {
            let mut view = vec![([0.; 3], 1.); count];
            if let Some(last) = view.last_mut() {
                *last = ([1., 0., 0.], 0.);
            }
            verify(&rows, view);
        }
        verify(&[], vec![]);
    }

    #[test]
    fn scalar_fallback_for_bad_geometry_or_insufficient_scratch() {
        let mut rows = [[[0.; 3], [1.; 3]]; 65];
        let cut = ([1., 0., 0.], -2.);
        for bad in [f32::NAN, f32::INFINITY, -1.] {
            rows[64][1][0] = bad;
            assert!(!refit::<true>(&rows, &mut [[[0.; 3]; 4]; 3], &mut [0]));
            verify(&rows, vec![cut]);
        }
        rows[64][1][0] = 2.;
        for (blocks, bits) in [(2, 1), (3, 0)] {
            let mut cache = vec![[[0.; 3]; 4]; blocks];
            let mut flags = vec![0; bits];
            let mut out = [u64::MAX; 2];
            execute::<true>(&rows, &[vec![cut]], &mut cache, &mut flags, &mut out);
            assert_eq!(out, [0, 1]);
            out = [u64::MAX; 2];
            execute::<true>(
                &rows,
                &[vec![cut], vec![cut]],
                &mut cache,
                &mut flags,
                &mut out,
            );
            assert_eq!(out, [0, 1]);
        }
    }

    #[test]
    fn equality_subnormal_overflow_and_nonfinite_support() {
        let values = [
            -f32::MAX,
            -1.,
            -f32::from_bits(1),
            -0.,
            0.,
            f32::from_bits(1),
            1.,
            f32::MAX,
        ];
        for &x in &values {
            for w in [0., -1., f32::MAX, f32::NAN] {
                let plane = ([1., -1., 0.], w);
                // Homogeneous blocks permit full rejection / acceptance (33 and 129 for classify4).
                verify(&[[[x, -x, 0.], [0.; 3]]; 33], vec![plane]);
                verify(&[[[x, -x, 0.], [0.; 3]]; 129], vec![plane]);
                let rows = values.map(|y| [[x, y, 0.], [y.abs(), 0., 0.]]);
                verify(&rows, vec![plane]);
            }
        }
    }
}
