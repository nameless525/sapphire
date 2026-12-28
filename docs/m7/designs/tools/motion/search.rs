//! AK5a. A cooked exact integer search over a fixed two-level partition.
//! Leaf labels are cook inputs. Search correctness does not depend on k-means quality.

use super::{
    det_ceil_isqrt_u64, LeafCluster40, RowMeta4, SplitRes10, SuperCentroid40, K2_D, K2_K, K2_SUPER,
    K2_SWITCH_PEN,
};
use std::mem::{size_of, size_of_val};

pub(super) type Features = [i8; K2_D];
pub(super) type Key = (u64, u32); // persistent clip ID and original source tick
pub(super) type Hit = (i32, Key);

#[derive(Clone, Copy)]
pub(super) struct Row {
    pub key: Key,
    pub set: u64,
    pub penalty: i32,
    pub features: Features,
    pub leaf: u8,
}

#[derive(Clone, Copy)]
pub(super) struct Query {
    pub features: Features,
    pub mask: u64,
    pub active: u64,
}

/// Sorted by persistent ID. A rank fits six bits, an in-clip tick offset fits 15.
/// Gaps are legal. Reject an unrepresentable span instead of renumbering the ticks.
struct Clips {
    ids: Box<[u64]>,
    start: Box<[u32]>,
}

impl Clips {
    fn cook(rows: &[Row]) -> Result<Self, &'static str> {
        let mut keys: Vec<_> = rows.iter().map(|r| r.key).collect();
        keys.sort_unstable();
        let (mut ids, mut start) = (Vec::new(), Vec::new());
        let mut last = None;
        for key @ (id, tick) in keys {
            if last == Some(key) {
                return Err("duplicate clip and tick");
            }
            last = Some(key);
            if ids.last() != Some(&id) {
                if ids.len() == 64 {
                    return Err("clip count");
                }
                ids.push(id);
                start.push(tick);
            } else if tick - start.last().unwrap() > 0x7fff {
                return Err("tick span");
            }
        }
        Ok(Self {
            ids: ids.into_boxed_slice(),
            start: start.into_boxed_slice(),
        })
    }

    #[inline]
    fn resolve(&self, code: u32) -> Key {
        let rank = (code >> 15) as usize;
        (self.ids[rank], self.start[rank] + (code & 0x7fff))
    }
}

pub(super) struct Bank {
    supers: [SuperCentroid40; K2_SUPER],
    leaves: [LeafCluster40; K2_K],
    regular_end: [u16; K2_K],
    clips: Clips,
    sets: Box<[u64]>,
    meta: Box<[RowMeta4]>,
    residual: Box<[SplitRes10]>,
    // All rows, including escapes, have four exact signed high coordinates.
    tails: Box<[[i8; 12]]>,
}

fn in_range(x: &Features) -> bool {
    x.iter().all(|&v| (-64..=63).contains(&v))
}

#[inline(always)]
fn norm2(a: &Features, b: &Features) -> i32 {
    // Each square <= 127². Widen before summing. All 16 plus penalties fit i32.
    let mut s = 0i32;
    for i in 0..K2_D {
        let d = i32::from(a[i]) - i32::from(b[i]);
        s += d * d;
    }
    s
}

/// With D = squared distance to center, R = ceil radius, b = incumbent minus
/// minimum penalties, a ball can win or tie only when sqrt(D) <= R + sqrt(b).
/// Subtract R²+b, check the sign *before* squaring, then compare to 4 R² b.
/// This retains boundary ties and has no query-time square roots or division.
#[inline(always)]
fn ball_possible(d: i32, radius: u16, b: i32) -> bool {
    if b < 0 {
        return false;
    }
    let r2 = i32::from(radius) * i32::from(radius);
    let gap = d - r2 - b;
    gap <= 0 || i64::from(gap) * i64::from(gap) <= 4 * i64::from(r2) * i64::from(b)
}

// Upper bound plus one for every legal row. It also bounds b in ball_possible.
const NONE: i32 = 16 * 127 * 127 + 35 + K2_SWITCH_PEN + 1;

impl Bank {
    pub(super) fn cook(
        rows: &[Row],
        super_cen: &[Features; K2_SUPER],
        leaf_cen: &[Features; K2_K],
    ) -> Result<Self, &'static str> {
        if rows.is_empty() || rows.len() > 32768 {
            return Err("row count");
        }
        if !super_cen.iter().chain(leaf_cen).all(in_range)
            || !rows.iter().all(|r| in_range(&r.features))
        {
            return Err("i7 range");
        }
        let clips = Clips::cook(rows)?;
        let mut sets: Vec<_> = rows.iter().map(|r| r.set).collect();
        sets.sort_unstable();
        sets.dedup();
        if sets.len() > 256 {
            return Err("set count");
        }
        let mut supers = [SuperCentroid40::default(); K2_SUPER];
        let mut leaves = [LeafCluster40::default(); K2_K];
        let mut regular_end = [0u16; K2_K];
        let mut meta = Vec::with_capacity(rows.len());
        let mut residual = Vec::with_capacity(rows.len());
        let mut tails = Vec::new();
        let mut order: Vec<_> = rows.iter().collect();
        let escape = |r: &Row| {
            (4..16).any(|d| {
                (i16::from(r.features[d]) - i16::from(leaf_cen[r.leaf as usize][d])).abs() > 7
            })
        };
        // Keeping escapes at the end makes the residual box proof apply to
        // the entire regular prefix. It must never be used for the suffix.
        order.sort_unstable_by_key(|r| (r.leaf, escape(r), r.key));
        for (s, sc) in supers.iter_mut().enumerate() {
            sc.cen = super_cen[s];
            sc.start_leaf = (16 * s) as u16;
            sc.end_leaf = sc.start_leaf + 16;
            sc.min_static_pen = u16::MAX;
            let mut super_d2 = 0;
            for c in 16 * s..16 * (s + 1) {
                let lf = &mut leaves[c];
                lf.cen = leaf_cen[c];
                lf.start_row = meta.len() as u16;
                lf.min_static_pen = u16::MAX;
                regular_end[c] = lf.start_row;
                let mut leaf_d2 = 0;
                while let Some(&r) = order.get(meta.len()).filter(|r| r.leaf as usize == c) {
                    if !(0..=35).contains(&r.penalty) || r.penalty % 5 != 0 {
                        return Err("penalty");
                    }
                    let clip = clips.ids.binary_search(&r.key.0).unwrap();
                    let offset = r.key.1 - clips.start[clip];
                    meta.push(
                        RowMeta4::pack(
                            offset as u16,
                            sets.binary_search(&r.set).unwrap() as u8,
                            clip as u8,
                            (r.penalty / 5) as u8,
                        )
                        .ok_or("metadata")?,
                    );
                    lf.set_union |= r.set;
                    lf.clip_bloom |= 1 << clip;
                    lf.min_static_pen = lf.min_static_pen.min(r.penalty as u16);
                    super_d2 = super_d2.max(norm2(&r.features, &sc.cen));
                    leaf_d2 = leaf_d2.max(norm2(&r.features, &lf.cen));
                    let delta = |d: usize| r.features[d] - lf.cen[d];
                    let hi_i8 = std::array::from_fn(delta);
                    let lo_i4 = if escape(r) {
                        let [lo, hi] = (tails.len() as u16).to_le_bytes();
                        tails.push(r.features[4..].try_into().unwrap());
                        [0, lo, hi, 0, 0, 0]
                    } else {
                        regular_end[c] += 1;
                        std::array::from_fn(|p| {
                            let digit = |d| (delta(d) + 8) as u8;
                            digit(4 + 2 * p) | (digit(5 + 2 * p) << 4)
                        })
                    };
                    residual.push(SplitRes10 { hi_i8, lo_i4 });
                }
                lf.end_row = meta.len() as u16;
                lf.r_ceil = det_ceil_isqrt_u64(leaf_d2 as u64) as u16;
                sc.min_static_pen = sc.min_static_pen.min(lf.min_static_pen);
                sc.clip_bloom |= lf.clip_bloom;
                sc.set_union |= lf.set_union;
            }
            sc.r_ceil = det_ceil_isqrt_u64(super_d2 as u64) as u16;
        }
        if 25 * tails.len() > rows.len() {
            return Err("escape rate");
        }
        let bank = Self {
            supers,
            leaves,
            regular_end,
            clips,
            sets: sets.into_boxed_slice(),
            meta: meta.into_boxed_slice(),
            residual: residual.into_boxed_slice(),
            tails: tails.into_boxed_slice(),
        };
        if bank.bytes() > 265 * 1024 {
            return Err("bank capacity");
        }
        Ok(bank)
    }

    pub(super) fn bytes(&self) -> usize {
        // Include the live owner, fixed arrays, every heap payload and reserved
        // clip directory slot. Temporary cook storage is not resident.
        size_of::<Self>()
            + size_of_val(&*self.clips.ids)
            + size_of_val(&*self.clips.start)
            + size_of_val(&*self.sets)
            + size_of_val(&*self.meta)
            + size_of_val(&*self.residual)
            + size_of_val(&*self.tails)
    }

    pub(super) fn escapes(&self) -> usize {
        self.tails.len()
    }

    pub(super) fn search(&self, q: &Query, work: &mut u64) -> Option<Hit> {
        if !in_range(&q.features) {
            return None;
        }
        let active = self.clips.ids.binary_search(&q.active).unwrap_or(64);
        let bit = 1u64.checked_shl(active as u32).unwrap_or(0);
        let penalty = |clips: u64, pen: u16| {
            i32::from(pen) + if clips & bit == 0 { K2_SWITCH_PEN } else { 0 }
        };
        let mut best = (NONE, u32::MAX);
        // Order affects cost only. Every candidate is tested on its own bound.
        let mut supers = [(0, 0u8); 16];
        let mut n = 0;
        for (i, sc) in self.supers.iter().enumerate() {
            if sc.set_union & q.mask != 0 {
                *work += 1;
                supers[n] = (norm2(&q.features, &sc.cen), i as u8);
                n += 1;
            }
        }
        supers[..n].sort_unstable();
        for &(d, i) in &supers[..n] {
            let sc = &self.supers[i as usize];
            if !ball_possible(
                d,
                sc.r_ceil,
                best.0 - penalty(sc.clip_bloom, sc.min_static_pen),
            ) {
                continue;
            }
            let mut leaves = [(0, 0u8); 16];
            let mut m = 0;
            for c in sc.start_leaf..sc.end_leaf {
                let lf = &self.leaves[c as usize];
                if lf.set_union & q.mask != 0 {
                    *work += 1;
                    leaves[m] = (norm2(&q.features, &lf.cen), c as u8);
                    m += 1;
                }
            }
            leaves[..m].sort_unstable();
            for &(d, c) in &leaves[..m] {
                let lf = &self.leaves[c as usize];
                let minimum = penalty(lf.clip_bloom, lf.min_static_pen);
                if !ball_possible(d, lf.r_ceil, best.0 - minimum) {
                    continue;
                }
                let rel: [i32; K2_D] =
                    std::array::from_fn(|j| i32::from(q.features[j]) - i32::from(lf.cen[j]));
                // Projection onto [-7,7]^12 is a lower bound on the tail
                // distance of every regular row, regardless of the four high axes.
                let mut tail_bound = 0;
                for x in &rel[4..] {
                    let margin = (x.abs() - 7).max(0);
                    tail_bound += margin * margin;
                }
                let split = self.regular_end[c as usize];
                let first = if tail_bound + minimum > best.0 {
                    split
                } else {
                    lf.start_row
                };
                *work += u64::from(lf.end_row - first);
                for r in first..lf.end_row {
                    let idx = r as usize;
                    let meta = self.meta[idx];
                    if self.sets[meta.set_idx()] & q.mask == 0 {
                        continue;
                    }
                    let clip = meta.clip_id();
                    let key = (u32::from(clip) << 15) | meta.tick_offset();
                    let mut score = meta.static_pen()
                        + if clip as usize == active {
                            0
                        } else {
                            K2_SWITCH_PEN
                        };
                    let sr = &self.residual[idx];
                    for (x, y) in rel.iter().zip(sr.hi_i8) {
                        let delta = x - i32::from(y);
                        score += delta * delta;
                    }
                    let regular = r < split;
                    if (score + if regular { tail_bound } else { 0 }, key) >= best {
                        continue;
                    }
                    if regular {
                        for (p, byte) in sr.lo_i4.iter().enumerate() {
                            let x = rel[4 + 2 * p] - (i32::from(byte & 15) - 8);
                            let y = rel[5 + 2 * p] - (i32::from(byte >> 4) - 8);
                            score += x * x + y * y;
                        }
                    } else {
                        let tag = u16::from_le_bytes([sr.lo_i4[1], sr.lo_i4[2]]);
                        for (&x, &y) in q.features[4..].iter().zip(&self.tails[tag as usize]) {
                            let delta = i32::from(x) - i32::from(y);
                            score += delta * delta;
                        }
                    }
                    best = best.min((score, key));
                }
            }
        }
        (best.0 < NONE).then(|| (best.0, self.clips.resolve(best.1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oracle(rows: &[Row], q: &Query) -> Option<Hit> {
        rows.iter()
            .filter(|row| row.set & q.mask != 0)
            .map(|row| {
                let mut score = i64::from(row.penalty);
                if row.key.0 != q.active {
                    score += i64::from(K2_SWITCH_PEN);
                }
                for d in 0..16 {
                    let delta = i64::from(row.features[d]) - i64::from(q.features[d]);
                    score += delta * delta;
                }
                (i32::try_from(score).unwrap(), row.key)
            })
            .min()
    }

    fn zero_bank(rows: &[Row]) -> Result<Bank, &'static str> {
        Bank::cook(rows, &[[0; 16]; K2_SUPER], &[[0; 16]; K2_K])
    }

    fn zero_row(key: Key, leaf: u8) -> Row {
        Row {
            key,
            set: 1,
            penalty: 0,
            features: [0; 16],
            leaf,
        }
    }

    #[test]
    fn persistent_id_and_tick_break_ties_across_equal_bounds() {
        let base = 1u64 << 50;
        let end = u32::MAX;
        let mut rows = [
            zero_row((base + 6, 0), 0),
            zero_row((base + 3, end), 1),
            zero_row((base + 3, end - 32_767), 255),
        ];
        let mut q = Query {
            features: [0; 16],
            mask: 1,
            active: base + 12,
        };
        for _ in 0..rows.len() {
            let bank = zero_bank(&rows).unwrap();
            let wanted = Some((18, (base + 3, end - 32_767)));
            assert_eq!(bank.search(&q, &mut 0), wanted);
            assert_eq!(oracle(&rows, &q), wanted);
            q.active = base + 6;
            assert_eq!(bank.search(&q, &mut 0), Some((0, (base + 6, 0))));
            q.active = base + 12;
            rows.rotate_left(1);
        }
        q.mask = 0;
        assert_eq!(zero_bank(&rows).unwrap().search(&q, &mut 0), None);
        q.mask = 1;
        q.features[15] = -65;
        assert_eq!(zero_bank(&rows).unwrap().search(&q, &mut 0), None);
    }

    #[test]
    fn triangle_test_includes_exact_boundary_and_rejects_just_outside() {
        // Test in squared integers. A double radical check on non-boundary
        // cases is independent from the implementation.
        for r in 0..=508u16 {
            for b in [0i32, 1, 2, 4, 31, 32, 127, 512, 1024, 65_536, NONE] {
                let edge = f64::from(r) + super::super::det_sqrt_f64(f64::from(b));
                let squared = edge * edge;
                let floor = (squared + 1e-8) as i32;
                assert!(ball_possible(floor, r, b));
                assert!(!ball_possible(floor + 1, r, b));
            }
            assert!(!ball_possible(0, r, -1));
        }
        // D=18, R=2, b=4. The old floor(sqrt(D)) test admitted this ball.
        assert!(!ball_possible(18, 2, 4));
        assert!(ball_possible(16, 2, 4));
    }

    #[test]
    fn outlier_can_win_after_the_regular_prefix_is_rejected() {
        let mut rows: Vec<_> = (0..25).map(|t| zero_row((8, t), 255)).collect();
        rows[0].features[4] = 63;
        rows[0].features[0] = -64;
        rows[1].leaf = 0;
        rows[1].features[0] = -64;
        rows[1].features[4] = 62;
        let mut leaves = [[0; 16]; K2_K];
        leaves[0] = rows[1].features;
        let mut supers = [[0; 16]; K2_SUPER];
        supers[0] = leaves[0];
        let bank = Bank::cook(&rows, &supers, &leaves).unwrap();
        let q = Query {
            features: rows[0].features,
            mask: 1,
            active: 8,
        };
        let mut work = 0;
        assert_eq!(bank.search(&q, &mut work), Some((0, (8, 0))));
        assert_eq!(work, 6); // two parents, two leaves, one regular and one escape
        assert_eq!(bank.escapes(), 1);
        rows[2].features[5] = -8;
        assert_eq!(
            Bank::cook(&rows, &supers, &leaves).err(),
            Some("escape rate")
        );
    }

    #[test]
    fn refuse_aliases_truncation_invalid_features_and_unfunded_banks() {
        let mut rows = [zero_row((12, 0), 0), zero_row((12, 0), 255)];
        assert_eq!(zero_bank(&rows).err(), Some("duplicate clip and tick"));
        rows[1].key.1 = 32_768;
        assert_eq!(zero_bank(&rows).err(), Some("tick span"));
        rows[1].key.1 = 8;
        for p in [-5, 1, 37, 40, 1_280] {
            rows[0].penalty = p;
            assert_eq!(zero_bank(&rows).err(), Some("penalty"));
        }
        rows[0].features[3] = 64;
        assert_eq!(zero_bank(&rows).err(), Some("i7 range"));
        let clips: Vec<_> = (0..65).map(|id| zero_row((id, 0), 0)).collect();
        assert_eq!(zero_bank(&clips).err(), Some("clip count"));
        let mut sets: Vec<_> = (0..257)
            .map(|t| Row {
                set: u64::from(t) + 1,
                ..zero_row((1, t), 0)
            })
            .collect();
        assert_eq!(zero_bank(&sets).err(), Some("set count"));
        sets.pop();
        assert!(zero_bank(&sets).is_ok());
        let mut full: Vec<_> = (0..32768).map(|t| zero_row((7, t), 0)).collect();
        assert_eq!(zero_bank(&full).err(), Some("bank capacity"));
        full.push(zero_row((8, 0), 0));
        assert_eq!(zero_bank(&full).err(), Some("row count"));
    }

    #[test]
    fn hostile_queries_match_wide_source_scan_after_reclustering() {
        let mut rng = super::super::Rng::new(0x8812_9118);
        let mut rows = Vec::new();
        for i in 0..1024 {
            let mut row = zero_row((u64::MAX - (i % 64), 1_000_000 - i as u32), i as u8);
            row.set = 1 << (i % 64) | 1 << ((i * 7) % 64);
            row.penalty = (i % 8) as i32 * 5;
            row.features = std::array::from_fn(|d| {
                if d < 4 || i % 31 == 0 {
                    rng.i8_range(-64, 63)
                } else {
                    rng.i8_range(-5, 5)
                }
            });
            rows.push(row);
        }
        let supers = std::array::from_fn(|_| std::array::from_fn(|_| rng.i8_range(-64, 63)));
        let leaves = std::array::from_fn(|_| {
            std::array::from_fn(|d| {
                if d < 4 {
                    rng.i8_range(-64, 63)
                } else {
                    rng.i8_range(-2, 2)
                }
            })
        });
        for _ in 0..2 {
            let bank = Bank::cook(&rows, &supers, &leaves).unwrap();
            for i in 0..512 {
                let mask = match i % 4 {
                    0 => 1 << (i % 64),
                    1 => 1 << 63,
                    2 => rng.next_u64(),
                    _ => u64::MAX,
                };
                let features = match i % 7 {
                    0 => [63; 16],
                    1 => [-64; 16],
                    2 => rows[i].features,
                    _ => std::array::from_fn(|_| rng.i8_range(-64, 63)),
                };
                let active = if i % 5 == 0 { 123 } else { rows[i].key.0 };
                let q = Query {
                    features,
                    mask,
                    active,
                };
                assert_eq!(bank.search(&q, &mut 0), oracle(&rows, &q), "query {i}");
            }
            rows.reverse();
            for row in &mut rows {
                row.leaf = rng.next_u64() as u8;
            }
        }
    }
}
