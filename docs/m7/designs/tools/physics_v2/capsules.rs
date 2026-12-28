//! Conservative per-axis interval index for a 48-capsule body. In contrast
//! with a monotonically growing spatial stamp, each changed interval can
//! remove its previous contribution exactly without touching the other IDs.
use super::{BodyCapsule, CapFast, CLOTH_DT, HERO_CAPS};

const BINS: usize = 32;
const AXES: [usize; 3] = [0, 1, 2];

#[derive(Clone, PartialEq, Debug)]
pub(super) struct CapsuleBands {
    masks: [[u64; BINS]; 3],
    endpoints: [[[u8; 2]; 3]; HERO_CAPS],
}

const _: () = assert!(HERO_CAPS <= 64 && std::mem::size_of::<CapsuleBands>() == 1056);

/// The outer bins include both tails. Monotonicity is all that is
/// required. A raised hand can leave the [-1,1]x[0,2]x[-1,1] body box.
#[inline]
fn bin(k: usize, x: f32) -> usize {
    let origin = if k == 1 { 0.0 } else { 1.0 };
    (((x + origin) * (0.5 * BINS as f32)) as usize).min(BINS - 1)
}

impl CapsuleBands {
    pub(super) fn build(caps: &[BodyCapsule; HERO_CAPS], work: &mut u64) -> Self {
        let mut index = Self {
            masks: [[0; BINS]; 3],
            endpoints: [[[0; 2]; 3]; HERO_CAPS],
        };
        for (i, c) in caps.iter().enumerate() {
            index.replace(i, c, 0.0, work);
        }
        index
    }

    /// Enclose the two endpoints and their common linear displacement.
    /// Callers can add a nonnegative bound for thickness and chord error.
    /// A capsule's endpoint interval [a,b) is prefix(b) XOR prefix(a).
    /// Its symmetric difference with a new interval therefore needs two
    /// bounded range flips. Publish only after both endpoints are updated.
    pub(super) fn replace(&mut self, i: usize, c: &BodyCapsule, pad: f32, work: &mut u64) {
        let bit = 1u64 << i;
        for k in AXES {
            *work += 1;
            let d = c.vel[k] * CLOTH_DT;
            let lo = c.a[k].min(c.b[k]) + d.min(0.0);
            let hi = c.a[k].max(c.b[k]) + d.max(0.0);
            let guard =
                64.0 * f32::EPSILON * (1.0 + lo.abs().max(hi.abs()) + d.abs() + c.rad + pad);
            let radius = (c.rad + pad) + guard;
            let next = [bin(k, lo - radius) as u8, (bin(k, hi + radius) + 1) as u8];
            for (old, new) in self.endpoints[i][k].iter_mut().zip(next) {
                let range = (*old).min(new) as usize..(*old).max(new) as usize;
                *work += range.len() as u64;
                for word in &mut self.masks[k][range] {
                    *word ^= bit;
                }
                *old = new;
            }
        }
    }

    #[cfg(test)]
    fn candidates(&self, p: [f32; 3]) -> u64 {
        self.lookup(p, &mut 0)
    }

    #[inline]
    fn lookup(&self, p: [f32; 3], work: &mut u64) -> u64 {
        // Transverse axes first on an upright rig.
        *work += 2;
        let transverse = self.masks[2][bin(2, p[2])] & self.masks[0][bin(0, p[0])];
        if transverse == 0 {
            return 0;
        }
        *work += 1;
        transverse & self.masks[1][bin(1, p[1])]
    }

    #[inline]
    pub(super) fn hits(&self, p: [f32; 3], caps: &[CapFast; HERO_CAPS], work: &mut u64) -> u64 {
        let mut candidates = self.lookup(p, work);
        let mut hits = 0;
        while candidates != 0 {
            let ci = candidates.trailing_zeros() as usize;
            candidates &= candidates - 1;
            *work += 1;
            hits |= u64::from(caps[ci].hits(p)) << ci;
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::super::{v3_add, v3_scale, SplitMix64};
    use super::*;

    #[test]
    fn p9_random_edits_and_restore_match_complete_rebuild() {
        let mut rng = SplitMix64::new(734358);
        let mut v = || [0; 3].map(|_| rng.f32_range(-2.0, 2.0));
        let mut caps = std::array::from_fn(|_| BodyCapsule {
            a: v(),
            b: v(),
            vel: v(),
            rad: 0.1,
        });
        let mut bands = CapsuleBands::build(&caps, &mut 0);
        for step in 0..600 {
            let id = step % HERO_CAPS;
            let mut c = BodyCapsule {
                a: v(),
                b: v(),
                vel: v3_scale(v(), 30.0),
                rad: 0.075,
            };
            if step % 8 == 0 {
                c.b = c.a;
            }
            caps[id] = c;
            let mut ops = 0;
            bands.replace(id, &c, 0.0, &mut ops);
            assert!(ops <= 3 + 6 * BINS as u64);
            assert_eq!(bands, CapsuleBands::build(&caps, &mut 0));
            // Every interpolated point on a translating segment is
            // covered by the same bit, including translated end caps.
            for offset in [0.0, 0.25, 0.5, 1.0] {
                for t in [0.0, 0.5, 1.0] {
                    let q = v3_add(v3_scale(c.a, offset), v3_scale(c.b, 1.0 - offset));
                    let mut p = v3_add(q, v3_scale(c.vel, t * CLOTH_DT));
                    p[0] += c.rad;
                    assert_ne!(bands.candidates(p) & (1 << id), 0);
                }
            }
            let fast = caps.map(|c| CapFast::new(&c));
            for _ in 0..32 {
                let p = v();
                let all = fast
                    .iter()
                    .enumerate()
                    .map(|(i, c)| u64::from(c.hits(p)) << i)
                    .sum();
                assert_eq!(bands.hits(p, &fast, &mut 0), all);
            }
        }
    }

    #[test]
    fn p9_outer_bins_and_exact_removal_cover_far_limbs() {
        let c = BodyCapsule {
            a: [-5.0, 2.5, 0.4],
            b: [-3.0, 2.9, 0.5],
            rad: 0.1,
            vel: [0.0; 3],
        };
        let mut index = CapsuleBands::build(&[c; HERO_CAPS], &mut 0);
        let all = (1 << HERO_CAPS) - 1;
        assert_eq!(index.candidates(c.a), all);
        let next = BodyCapsule {
            a: [4.0, -0.8, 1.0],
            b: [4.0, -0.7, 1.0],
            ..c
        };
        index.replace(47, &next, 0.1, &mut 0);
        assert_eq!(index.candidates(c.b), all ^ (1 << 47));
        assert_eq!(index.candidates(next.a), 1 << 47);
        assert_eq!(index.candidates([4.0, -0.8, 0.8]), 1 << 47);
    }
}
