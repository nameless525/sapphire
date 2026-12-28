//! K6 uses a Cartesian chart for the arithmetic benchmark. A wrapped
//! twist is not such a chart. A separate periodic control below exercises
//! that distinction without changing the dimensions of the network.

use super::{det_sqrt_f32, WendlandCenter8};

const COUNT: usize = 27;
pub(super) type Centers = [WendlandCenter8; COUNT];
pub(super) type Grid = [u32; 64];
pub(super) const ALL: u32 = (1 << COUNT) - 1;
const EDGE: i64 = 2048; // half a unit in Q12

/// The support test uses exactly the centers and radii the runtime sees.
/// A decoded radius can round *up* relative to its authoring value.
/// All 3 squared differences of i16 coordinates together fit i64.
pub(super) fn cook(centers: &Centers) -> Option<Grid> {
    if centers.iter().any(|c| c.radius_q12 == 0) {
        return None;
    }
    let mut masks = [0; 64];
    for (cell, mask) in masks.iter_mut().enumerate() {
        for (k, c) in centers.iter().enumerate() {
            let mut nearest2 = 0;
            for d in 0..3 {
                let low = EDGE * ((cell >> (4 - 2 * d)) & 3) as i64;
                let v = i64::from(c.xyz_q12[d]);
                let delta = v - v.clamp(low, low + EDGE);
                nearest2 += delta * delta;
            }
            if nearest2 < i64::from(c.radius_q12).pow(2) {
                *mask |= 1 << k;
            }
        }
    }
    Some(masks)
}

#[inline(always)]
pub(super) fn candidates(point: [i16; 3], grid: &Grid) -> u32 {
    if point.iter().any(|&x| !(0..=8192).contains(&x)) {
        return ALL;
    }
    let [x, y, z] = point.map(|x| (x as usize >> 11).min(3));
    grid[(x << 4) | (y << 2) | z]
}

/// Visit centers in source order. Masking deletes only exact zero terms.
#[inline(always)]
pub(super) fn sum(point: [i16; 3], centers: &Centers, mut mask: u32) -> f32 {
    let mut sum = 0.0;
    while mask != 0 {
        let k = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let center = centers[k];
        let mut d2 = 0i64;
        for d in 0..3 {
            let delta = i64::from(point[d]) - i64::from(center.xyz_q12[d]);
            d2 += delta * delta;
        }
        let r = i64::from(center.radius_q12);
        if d2 < r * r {
            let t = det_sqrt_f32(d2 as f32) / (r as f32);
            let s = 1.0 - t;
            let s2 = s * s;
            sum += s2 * s2 * (4.0 * t + 1.0);
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::super::{cholesky_min_pivot, det_sqrt_f64, Rng};
    use super::*;

    #[test]
    fn q12_cell_boundaries_and_external_points_match_the_entire_cartesian_sum() {
        let mut rng = Rng::new(0x5aa55aa5);
        let mut centers: Centers = std::array::from_fn(|_| WendlandCenter8 {
            xyz_q12: std::array::from_fn(|_| (rng.next_u64() % 12288) as i16 - 2048),
            radius_q12: (rng.next_u64() % 8192 + 1) as u16,
        });
        centers[0] = WendlandCenter8 {
            xyz_q12: [i16::MIN; 3],
            radius_q12: u16::MAX,
        };
        centers[1] = WendlandCenter8 {
            xyz_q12: [i16::MAX; 3],
            radius_q12: 1,
        };
        let grid = cook(&centers).unwrap();
        for i in 0..5000 {
            let p = match i {
                0 => [i16::MAX; 3],
                1 => [i16::MIN; 3],
                2..=76 => {
                    std::array::from_fn(|d| ((i / 3 + d) % 5) as i16 * 2048 + (i % 3) as i16 - 1)
                }
                _ => std::array::from_fn(|_| (rng.next_u64() % 8193) as i16),
            };
            let mask = candidates(p, &grid);
            assert_eq!(
                sum(p, &centers, mask).to_bits(),
                sum(p, &centers, ALL).to_bits()
            );
            for (j, c) in centers.iter().enumerate() {
                let d2: i64 = (0..3)
                    .map(|d| (i64::from(p[d]) - i64::from(c.xyz_q12[d])).pow(2))
                    .sum();
                if d2 < i64::from(c.radius_q12).pow(2) {
                    assert_ne!(mask & (1 << j), 0);
                }
            }
        }
        centers[0].radius_q12 = 0;
        assert!(cook(&centers).is_none());
    }

    // Test-only 4D chart. The Z/W pair of the relative unit quaternion
    // represents the half twist. Double its angle without atan2. Real rigs
    // still need a certified fade before the singularity and a refit.
    fn periodic(swing: [f64; 2], zw: [f64; 2], scale: f64) -> Option<[f64; 4]> {
        let [z, w] = zw;
        let d = z * z + w * w;
        if !d.is_finite() || d <= 1e-12 {
            return None;
        }
        Some([
            swing[0],
            swing[1],
            scale * (w * w - z * z) / d,
            scale * 2.0 * z * w / d,
        ])
    }

    fn kernel4(a: [f64; 4], b: [f64; 4], radius: f64) -> f64 {
        let d = (0..4).map(|i| (a[i] - b[i]).powi(2)).sum();
        let u = det_sqrt_f64(d) / radius;
        (1.0 - u).max(0.0).powi(5) * (1.0 + 5.0 * u)
    }

    #[test]
    fn wrapped_twist_can_make_the_3d_gram_indefinite() {
        // Four quarter turns, no swing, scale 1/4, support radius pi/2.
        // Alternating signs are an eigenvector with eigenvalue -5/64.
        let values = [1.0, 81.0 / 128.0, 3.0 / 16.0, 81.0 / 128.0];
        let wrapped: Vec<Vec<_>> = (0..4)
            .map(|i| (0..4).map(|j| values[(i + 4 - j) % 4]).collect())
            .collect();
        assert_eq!(values[0] - values[1] + values[2] - values[3], -5.0 / 64.0);
        assert!(cholesky_min_pivot(&wrapped) < 0.0);
        let pts = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [-1.0, 1.0]]
            .map(|pair| periodic([0.0; 2], pair, 0.25).unwrap());
        let gram: Vec<Vec<_>> = pts
            .iter()
            .map(|&a| {
                pts.iter()
                    .map(|&b| kernel4(a, b, std::f64::consts::FRAC_PI_2))
                    .collect()
            })
            .collect();
        assert!(cholesky_min_pivot(&gram) > 0.0);
        let sample = |zw| periodic([0.1, 0.3], zw, 0.25);
        assert_eq!(sample([1.0, 0.2]), sample([-1.0, -0.2]));
        assert_eq!(sample([0.0; 2]), None);
        assert!(
            kernel4(
                sample([1.0, 1e-7]).unwrap(),
                sample([-1.0, 1e-7]).unwrap(),
                1.0
            ) > 1.0 - 1e-12
        );
    }

    #[test]
    fn an_admissible_rank_six_weight_can_still_jump_at_the_twist_seam() {
        // One nonzero path of the 24-output L24b order. Even when every
        // product fits, the angular coordinate can have a discontinuity.
        let path = |twist: f32| {
            let x = super::super::det_round_rne_i32(twist * 40.425354).clamp(-127, 127);
            let z = (64 * x + 32) >> 6;
            let y = ((127 * z).max(0) + 256) >> 9;
            let q11 = (127 * y + 4) >> 3;
            (x, q11)
        };
        let edge = std::f32::consts::PI - 1e-6;
        assert_eq!(path(edge), (127, 508));
        assert_eq!(path(-edge), (-127, 0));
        let mm_per_unit = 40.0;
        assert_eq!(
            mm_per_unit * (path(edge).1 - path(-edge).1) as f32 / 2048.0,
            9.921875
        );
    }
}
