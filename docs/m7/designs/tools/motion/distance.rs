//! AK5c. Look up the *source interval*, never an interpolated approximation
//! to its inverse. A shape hint earns compression only by reconstructing
//! every authored f32 knot, including the endpoint and any flat sections.

use super::{curve_phase, det_sqrt_f32};

pub(super) const SAMPLES: usize = 128;
// 60 byte offsets + three f32s + a nullable pointer fit 80 B on the
// supported 64-bit hosts. The last offset is the exclusive end.
const BINS: usize = 59;
pub(super) type Curve = [f32; SAMPLES];

pub(super) struct Basis([[f32; 2]; SAMPLES]);

impl Basis {
    pub(super) fn new() -> Self {
        Self(std::array::from_fn(|i| {
            let p = i as f32 / (SAMPLES - 1) as f32;
            [p, det_sqrt_f32(p)]
        }))
    }

    #[inline(always)]
    fn knot(&self, i: usize, length: f32, bend: f32) -> f32 {
        let [p, root] = self.0[i];
        length * p * (1.0 - bend + bend * root)
    }
}

// For finite distances in [0, length] this exact sequence of f32
// operations is monotone. Use it at both cook and lookup, including
// when a knot and its neighbor round into the same bin.
#[inline(always)]
fn bin(distance: f32, scale: f32) -> usize {
    ((distance * scale) as usize).min(BINS - 1)
}

pub(super) struct Index {
    length: f32,
    bend: f32,
    scale: f32,
    first: [u8; BINS + 1],
    // An unrelated curve retains all its keys. This is a separately priced
    // cook choice. No fallback construction or allocation during playback.
    dense: Option<Box<Curve>>,
}

impl Index {
    pub(super) fn cook(curve: &Curve, bend: f32, basis: &Basis) -> Result<Self, &'static str> {
        let length = curve[SAMPLES - 1];
        if curve[0] != 0.0
            || length <= 0.0
            || !curve.iter().all(|x| x.is_finite())
            || curve.windows(2).any(|pair| pair[0] > pair[1])
        {
            return Err("invalid root distance curve");
        }
        let scale = BINS as f32 / length;
        let exact = scale.is_finite()
            && (0.0..=1.0).contains(&bend)
            && curve
                .iter()
                .enumerate()
                .all(|(i, x)| x.to_bits() == basis.knot(i, length, bend).to_bits());
        let mut first = [0u8; BINS + 1];
        if exact {
            for value in curve {
                first[bin(*value, scale) + 1] += 1;
            }
            for i in 0..BINS {
                first[i + 1] += first[i];
            }
        }
        Ok(Self {
            length,
            bend: if exact { bend } else { 0.0 },
            scale: if exact { scale } else { 0.0 },
            first,
            dense: (!exact).then(|| Box::new(*curve)),
        })
    }

    pub(super) fn extra_bytes(&self) -> usize {
        usize::from(self.dense.is_some()) * std::mem::size_of::<Curve>()
    }

    /// Earliest phase reaching the requested distance. Clamp requests
    /// outside the traveled interval. An invalid query cannot move a cursor.
    #[inline]
    pub(super) fn phase(&self, dist: f32, basis: &Basis, mut probe: impl FnMut()) -> Option<f32> {
        if !dist.is_finite() {
            return None;
        }
        if let Some(curve) = &self.dense {
            return Some(curve_phase(&curve[..], dist, probe));
        }
        if dist <= 0.0 {
            return Some(0.0);
        }
        if dist > self.length {
            return Some(1.0);
        }
        let b = bin(dist, self.scale);
        let knot = |i| basis.knot(i, self.length, self.bend);
        // Every earlier bin has distance < dist, every later one > dist.
        // An empty bin is valid. Its insertion index is already the answer.
        probe();
        probe();
        let mut lo = self.first[b] as usize;
        let mut hi = self.first[b + 1] as usize;
        while hi - lo > 2 {
            probe();
            let k = (lo + hi) >> 1;
            if knot(k) < dist {
                lo = k + 1;
            } else {
                hi = k;
            }
        }
        // The insertion point now lies in [lo, lo+2]. Evaluate the
        // two comparisons independently. Padding on the right is >=
        // dist. At the last knot we pad on the left with a value < dist.
        probe();
        probe();
        let start = lo.min(SAMPLES - 2);
        lo = start + usize::from(knot(start) < dist) + usize::from(knot(start + 1) < dist);
        // The certified knots bound dist in (0, length]. First reach gives
        // a strictly positive denominator even next to a plateau.
        let (left, right) = (knot(lo - 1), knot(lo));
        let f = (dist - left) / (right - left);
        Some(((lo - 1) as f32 + f) / (SAMPLES - 1) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authored(length: f32, bend: f32) -> Curve {
        std::array::from_fn(|i| {
            let p = i as f32 / 127.0;
            length * p * (1.0 - bend + bend * det_sqrt_f32(p))
        })
    }

    fn check_neighbors(curve: &Curve, index: &Index, basis: &Basis, d: f32) {
        for dist in [
            f32::from_bits(d.to_bits().saturating_sub(1)),
            d,
            f32::from_bits(d.to_bits() + 1),
        ] {
            let expected = curve_phase(curve, dist, || ());
            let actual = index.phase(dist, basis, || ()).unwrap();
            assert_eq!(actual.to_bits(), expected.to_bits(), "d={dist}");
        }
    }

    #[test]
    fn every_source_key_and_bin_edge_matches_to_one_ulp_either_side() {
        let basis = Basis::new();
        for c in 0..64 {
            let bend = c as f32 / 63.0;
            let length = 3.0 + 0.5 * (c % 5) as f32;
            let curve = authored(length, bend);
            let index = Index::cook(&curve, bend, &basis).unwrap();
            assert_eq!(index.extra_bytes(), 0);
            for &dist in &curve {
                check_neighbors(&curve, &index, &basis, dist);
            }
            for i in 0..=BINS {
                check_neighbors(&curve, &index, &basis, i as f32 / index.scale);
            }
            for i in 0..4096 {
                let d = length * i as f32 / 4095.0;
                assert_eq!(
                    index.phase(d, &basis, || ()),
                    Some(curve_phase(&curve, d, || ()))
                );
            }
        }
    }

    #[test]
    fn the_legacy_inverse_can_miss_the_contact_by_twenty_millimeters() {
        let length = 4.5;
        let curve = authored(length, 1.0);
        let basis = Basis::new();
        let dist = 0.0462;
        let index = Index::cook(&curve, 1.0, &basis).unwrap();
        let lut = super::super::DistLut128 {
            inv_phase: std::array::from_fn(|i| {
                curve_phase(&curve, length * i as f32 / 31.0, || ())
            }),
        };
        let legacy = lut.inv_phase[1] * (dist / length * 31.0);
        let world = |phase: f32| {
            let at = phase * 127.0;
            let i = at as usize;
            curve[i] + (curve[i + 1] - curve[i]) * (at - i as f32)
        };
        assert!(dist - world(legacy) > 0.020);
        let now = index.phase(dist, &basis, || ()).unwrap();
        assert_eq!(now, curve_phase(&curve, dist, || ()));
        assert!((world(now) - dist).abs() < 1e-7);
    }

    #[test]
    fn retain_unknown_keys_choose_the_first_plateau_edge_and_reject_bad_curves() {
        let basis = Basis::new();
        let mut curve = authored(2.0, 0.5);
        curve[24] = f32::from_bits(curve[24].to_bits() + 1);
        let index = Index::cook(&curve, 0.5, &basis).unwrap();
        assert_eq!(index.extra_bytes(), 512);
        check_neighbors(&curve, &index, &basis, curve[24]);
        curve[1] = 1e-9;
        curve[2] = 2e-9;
        curve[3..6].fill(3e-9);
        curve[121..].fill(2.0);
        let index = Index::cook(&curve, 0.5, &basis).unwrap();
        for (d, i) in [(0.0, 0), (1e-9, 1), (3e-9, 3), (2.0, 121)] {
            assert_eq!(index.phase(d, &basis, || ()), Some(i as f32 / 127.0));
        }
        assert_eq!(index.phase(-1.0, &basis, || ()), Some(0.0));
        assert_eq!(index.phase(3.0, &basis, || ()), Some(1.0));
        assert_eq!(index.phase(f32::NAN, &basis, || ()), None);
        for bad in [-1.0, f32::NAN, f32::INFINITY] {
            curve[11] = bad;
            assert!(Index::cook(&curve, 0.5, &basis).is_err());
        }
        assert!(Index::cook(&[0.0; 128], 0.0, &basis).is_err());
    }
}
