//! Direct native overlap fixture. All local geometry uses the stored axes
//! and half extents widened before arithmetic. No GJK tolerances, iterations,
//! world-space f32 subtraction or near-parallel axis cutoff.
use super::{
    aabb_overlap_f64, canon_neg_zero_f32, qbvh_window_fill, BvhNode, DetRound, ObbWorld,
    QbvhWindow128, UprightCapsuleQuery,
};

type Vec3 = [f64; 3];
const XYZ: [usize; 3] = [0, 1, 2];
const WINDOW_HALF: f64 = 4.5;

#[inline]
fn dot(x: Vec3, y: Vec3) -> f64 {
    (x[0] * y[0] + x[1] * y[1]) + x[2] * y[2]
}

// Suppress broad-phase pruning outside the certified envelope. This box
// cannot fit a window, so the direct path runs the ordinary live filters.
const FULL: (Vec3, Vec3) = ([-f64::MAX; 3], [f64::MAX; 3]);

impl ObbWorld {
    /// Shared build-time bound for the solver's actual world-to-local map A.
    /// The stored f32 axes are only approximately orthogonal. A transpose
    /// support alone can miss a grazing hit before the f16 filter even runs.
    pub(super) fn bounds(&self) -> (Vec3, Vec3) {
        let rows = self.axes.map(|v| v.map(f64::from));
        let columns = XYZ.map(|k| rows.map(|row| row[k]));
        let h = self.half_ext.map(f64::from);
        let e = columns.map(|column| dot(column.map(f64::abs), h));
        // E bounds the maximum absolute row sum of I - A^T A. Widened
        // f32 products are exact. Cover the three-term sums and subtraction.
        let mut defect = 0.0_f64;
        for i in XYZ {
            let mut sum = 0.0;
            for j in XYZ {
                let identity = if i == j { 1.0 } else { 0.0 };
                sum += (identity - dot(columns[i], columns[j])).abs();
            }
            let upper = sum + 32.0 * f64::EPSILON;
            if !(upper < 0.5) {
                return FULL;
            }
            defect = defect.max(upper);
        }
        // At any accepted segment point p relative to the box center,
        // A p = b + u with |b| <= h componentwise and ||u||_2 <= radius.
        // Thus |p_k| <= e_k + n radius + E ||p||_inf, where every column
        // norm is <= sqrt(1+E) <= n. Solve the maximum inequality and
        // subtract the radius already charged to the capsule AABB.
        let n = 1.0 + 0.5 * defect;
        let max_e = e[0].max(e[1]).max(e[2]);
        let max_p = (max_e + n * WINDOW_HALF) / (1.0 - defect);
        // Include rounding of the local projection, segment offset (length
        // <= 2 * WINDOW_HALF), support sum and world-coordinate endpoints.
        let round = 512.0 * f64::EPSILON;
        let pad = (n - 1.0) * WINDOW_HALF + defect * max_p;
        let extent = XYZ.map(|k| {
            e[k] + pad + round * (self.center[k].abs() + max_p + 2.0 * WINDOW_HALF)
        });
        (
            XYZ.map(|k| self.center[k] - extent[k]),
            XYZ.map(|k| self.center[k] + extent[k]),
        )
    }
}

/// Distance from a segment to a box is convex. The derivative of HALF THE
/// SQUARED distance is continuous and affine between at most six face
/// crossings. At each crossing its sign discards one entire side. No sort,
/// new candidate list or fixed epsilon is needed, even at parallel faces.
#[inline]
fn closest(start: Vec3, d: Vec3, h: Vec3, len: f64) -> Vec3 {
    // Validate once for all offsets. Each component then uses the same
    // finite clamp without rechecking the interval at each face crossing.
    assert!((h[0] >= 0.0) & (h[1] >= 0.0) & (h[2] >= 0.0));
    let offset = |s: f64| {
        let component = |k: usize| {
            let x = start[k] + s * d[k];
            x - x.max(-h[k]).min(h[k])
        };
        [component(0), component(1), component(2)]
    };
    let first = offset(0.0);
    if dot(d, first) >= 0.0 {
        return first;
    }
    let last = offset(len);
    if dot(d, last) <= 0.0 {
        return last;
    }
    let (mut lo, mut hi) = (0.0, len);
    for k in XYZ {
        if d[k] != 0.0 {
            for face in [-h[k], h[k]] {
                let s = (face - start[k]) / d[k];
                if s > lo && s < hi {
                    let diff = offset(s);
                    let g = dot(diff, d);
                    if g == 0.0 {
                        return diff;
                    }
                    if g > 0.0 {
                        hi = s;
                    } else {
                        lo = s;
                    }
                }
            }
        }
    }
    let mid = (lo + hi) * 0.5;
    let (mut num, mut den) = (0.0, 0.0);
    for k in XYZ {
        let x = start[k] + mid * d[k];
        if x.abs() > h[k] {
            num += (h[k].copysign(x) - start[k]) * d[k];
            den += d[k] * d[k];
        }
    }
    offset(if den == 0.0 {
        mid
    } else {
        (num / den).clamp(lo, hi)
    })
}

/// The difference of the box and the centre segment has at most six
/// distinct facet directions. Strict improvement preserves face-first ties.
fn embedded(start: Vec3, d: Vec3, h: Vec3, half: f64) -> (f64, Vec3) {
    let midpoint = XYZ.map(|k| start[k] + half * d[k]);
    let mut best = f64::MAX;
    let mut normal = [0.0; 3];
    // The first three directions are already unit axes. Preserve the
    // face-first tie break and the two live components of each cross.
    for k in XYZ {
        let side = midpoint[k];
        let depth = h[k] + half * d[k].abs() - side.abs();
        if depth < best {
            best = depth;
            normal = [0.; 3];
            normal[k] = if side < 0.0 { -1.0 } else { 1.0 };
        }
    }
    for (i, j) in [(1, 2), (2, 0), (0, 1)] {
        let length = (d[i] * d[i] + d[j] * d[j]).sqrt();
        if length == 0.0 {
            continue;
        }
        let a = -d[j] / length;
        let b = d[i] / length;
        let side = midpoint[i] * a + midpoint[j] * b;
        let depth =
            (h[i] * a.abs() + h[j] * b.abs()) + half * (d[i] * a + d[j] * b).abs() - side.abs();
        if depth < best {
            best = depth;
            normal = [0.; 3];
            normal[i] = if side < 0.0 { -a } else { a };
            normal[j] = if side < 0.0 { -b } else { b };
        }
    }
    (-best, normal)
}

#[inline]
pub(super) fn analytic_upright_capsule_obb(
    q: &UprightCapsuleQuery,
    obb: &ObbWorld,
) -> (bool, f32, [f32; 3]) {
    const MISS: (bool, f32, [f32; 3]) = (false, 10.0, [0.0, 1.0, 0.0]);
    let axes = obb
        .axes
        .map(|a| a.map(|x| f64::from(canon_neg_zero_f32(x))));
    let rel = XYZ.map(|k| q.base[k] - obb.center[k]);
    let start = axes.map(|a| dot(rel, a));
    let d = axes.map(|a| a[1]);
    let (half, radius) = (f64::from(q.half_height), f64::from(q.radius));
    let h = obb.half_ext.map(f64::from);
    for k in XYZ {
        let end = start[k] + (2.0 * half) * d[k];
        let r = h[k] + radius;
        if ((start[k] > r) & (end > r)) | ((start[k] < -r) & (end < -r)) {
            return MISS;
        }
    }
    let delta = closest(start, d, h, 2.0 * half);
    let d2 = dot(delta, delta);
    if d2 > radius * radius {
        return MISS;
    }
    let distance = d2.sqrt();
    let (gap, local) = if distance > 1e-6 {
        (distance, delta.map(|v| v / distance))
    } else {
        // The SAT overlap already includes the entire segment offset.
        // Adding distance once more double-counts a sub-micron separation.
        embedded(start, d, h, half)
    };
    let normal = XYZ.map(|k| canon_neg_zero_f32(dot(local, axes.map(|axis| axis[k])) as f32));
    (true, (gap - radius) as f32, normal)
}

/// Gather all leaves overlapping the snapped cube, *before* filtering.
/// An exclusion hash collision then causes at worst extra live tests.
/// The BVH is immutable for the lifetime of the epoch in the tag.
pub(super) fn fill(center: Vec3, bvh: &[BvhNode], work: &mut u64) -> Option<QbvhWindow128> {
    let c = center.map(|v| f64::from(((v * 8.0).det_round() * 0.125) as f32));
    let lo = c.map(|v| v - WINDOW_HALF);
    let hi = c.map(|v| v + WINDOW_HALF);
    let mut leaves = [(0, [0.0; 3], [0.0; 3]); 8];
    let mut count = 0;
    let mut stack = [0usize; 64];
    let mut sp = usize::from(!bvh.is_empty());
    while sp != 0 {
        sp -= 1;
        let node = &bvh[stack[sp]];
        *work += 1;
        if !aabb_overlap_f64(lo, hi, node.min, node.max) {
            continue;
        }
        if node.left < 0 {
            *leaves.get_mut(count)? = ((-node.left - 1) as u32, node.min, node.max);
            count += 1;
        } else {
            stack[sp] = node.left as usize;
            *stack.get_mut(sp + 1)? = node.right as usize;
            sp += 2;
        }
    }
    qbvh_window_fill(c, &leaves[..count])
}

impl UprightCapsuleQuery {
    #[inline(always)]
    pub(super) fn bounds(&self) -> (Vec3, Vec3) {
        // Larger capsules may still use the direct solver, but its tree
        // must then visit all leaves. The same guard disallows window reuse.
        if self.radius > WINDOW_HALF as f32 || self.half_height > WINDOW_HALF as f32 {
            return FULL;
        }
        let radius = f64::from(self.radius);
        let mut hi = self.base.map(|x| x + radius);
        hi[1] = self.base[1] + (2.0 * f64::from(self.half_height) + radius);
        (self.base.map(|x| x - radius), hi)
    }

    #[inline(always)]
    pub(super) fn contained(&self, center: Vec3) -> bool {
        let (lo, hi) = self.bounds();
        let within =
            |k: usize| (center[k] - WINDOW_HALF <= lo[k]) & (hi[k] <= center[k] + WINDOW_HALF);
        within(0) & within(1) & within(2)
    }

    // One static layer and at most one excluded leaf in this fixture.
    #[inline]
    pub(super) fn eligible(&self, leaf: usize) -> bool {
        (self.query_mask & 1) != 0 && self.excluded_leaf != Some(leaf as u32)
    }
}
