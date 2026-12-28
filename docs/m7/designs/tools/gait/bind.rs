//! Check a prospective immutable binding against the independently retained
//! source generation. No dependence on the order, masks or pruning from search.
use super::*;

type Check<T> = Result<T, &'static str>;
macro_rules! check {
    ($condition:expr,$reason:literal) => {
        if !($condition) {
            return Err($reason);
        }
    };
}

/// Charge all in-flight versions. 'additional' covers any host allocator,
/// delivery, or per-index metadata beyond the typed image. The caller counts
/// other users of the 32 MiB clip bank, including tracks, exits and staging.
#[derive(Clone, Copy)]
pub(super) struct Charge {
    pub species: u64,
    pub generation: u64,
    pub image: usize,
    pub additional: usize,
}

pub(super) fn admit(live: &[Charge], other_clip_bytes: usize) -> Check<usize> {
    let mut total = 0usize;
    let mut species = 0;
    for (i, c) in live.iter().enumerate() {
        check!(c.image > 0, "missing image");
        let bytes = c.image.checked_add(c.additional).ok_or("charge overflow")?;
        check!(bytes <= CAP, "index limit");
        total = total.checked_add(bytes).ok_or("charge overflow")?;
        check!(total <= TOTAL, "search pool");
        let mut first = true;
        for old in &live[..i] {
            if old.species == c.species {
                first = false;
                check!(old.generation != c.generation, "duplicate generation");
            }
        }
        species += usize::from(first);
        check!(species <= 4, "species limit");
    }
    check!(
        other_clip_bytes <= 32 * 1024 * 1024 - total,
        "shared clip bank"
    );
    Ok(total)
}

fn ordered(bounds: &Aabb) -> bool {
    valid(&bounds.lo) && valid(&bounds.hi) && bounds.lo.iter().zip(bounds.hi).all(|(&a, b)| a <= b)
}

impl Bank {
    pub(super) fn validate(&self, source: &[Source], generation: u64, legs: usize) -> Check<()> {
        let h = &self.h;
        check!(
            matches!(legs, 4 | 6 | 8 | 12)
                && h.legs as usize == legs
                && h.generation == generation
                && h.version == 1
                && h.reserved == [0; 8]
                && h.scale == scales(legs),
            "header"
        );
        check!(
            (1..=18000).contains(&source.len())
                && h.n_rows as usize == source.len()
                && self.meta.len() == source.len(),
            "source count"
        );
        check!(
            (1..=64).contains(&h.n_clips)
                && h.n_clips as usize == self.clips.len()
                && (1..=MAX_LEAVES).contains(&h.n_leaves)
                && h.n_leaves as usize == self.leaves.len()
                && (1..=2560).contains(&h.n_preds)
                && h.n_preds as usize == self.predicates.len()
                && (1..=256).contains(&h.n_sets)
                && h.n_sets as usize == self.sets.len(),
            "directory counts"
        );
        check!(
            self.data.len() <= DATA
                && self.data.len().checked_sub(GUARD) == Some(h.bytes as usize)
                && self.data[h.bytes as usize..].iter().all(|&b| b == 0)
                && self.used_bytes() <= CAP,
            "stream"
        );
        let mut rows: Vec<_> = source.iter().collect();
        rows.sort_unstable_by_key(|r| r.key);
        check!(rows.windows(2).all(|w| w[0].key < w[1].key), "source keys");
        check!(self.sets.windows(2).all(|s| s[0] < s[1]), "set order");
        let mut seen = vec![false; rows.len()];
        let mut seen_sets = [false; 256];
        let mut groups = rows.chunk_by(|a, b| a.key.0 == b.key.0);
        let (mut leaf, mut pred, mut row, mut offset) = (0, 0, 0, 0);
        for c in &self.clips {
            let group = groups.next().ok_or("extra clip")?;
            check!(
                (c.id, c.start) == group[0].key
                    && c.tags.rig as usize == legs
                    && c.tags.style != 0
                    && c.tags.load != 0
                    && c.tags.direction != 0,
                "clip identity"
            );
            check!(
                c.first as usize == leaf
                    && c.first < c.end
                    && c.end <= h.n_leaves
                    && c.pred0 as usize == pred
                    && (1..=64).contains(&c.n_pred)
                    && pred + c.n_pred as usize <= self.predicates.len(),
                "clip range"
            );
            check!(
                ordered(&c.bb)
                    && ordered(&c.gap)
                    && group.iter().all(|r| valid(&r.features))
                    && c.bb == Aabb::new(group)
                    && c.gap == gap(group),
                "clip bounds"
            );
            let mut used = 0u64;
            let mut min_pen = u8::MAX;
            let mut union = 0;
            let mut enabled = 0;
            for l in &self.leaves[leaf..c.end as usize] {
                let n = l.n as usize;
                check!(
                    (1..=64).contains(&n)
                        && l.first as usize == row
                        && row + n <= source.len()
                        && l.offset as usize == offset
                        && ordered(&l.bb)
                        && l.stride as usize == l.bb.stride()
                        && offset + n * l.stride as usize <= h.bytes as usize,
                    "leaf extent"
                );
                let mut bb = Aabb {
                    lo: [63; 24],
                    hi: [-64; 24],
                };
                let mut masks = 0;
                for i in row..row + n {
                    let [a, b, d] = self.meta[i];
                    let bits = u32::from_le_bytes([a, b, d, 0]);
                    let tick = c.start.checked_add(bits & 32767).ok_or("tick overflow")?;
                    let id = rows
                        .binary_search_by_key(&(c.id, tick), |r| r.key)
                        .map_err(|_| "unknown key")?;
                    check!(!seen[id], "duplicate row");
                    seen[id] = true;
                    let r = rows[id];
                    let code = (bits >> 18) as usize;
                    check!(code < c.n_pred as usize, "predicate index");
                    used |= 1 << code;
                    let [set, lo, hi, lead, stance] = self.predicates[pred + code];
                    let sets = *self.sets.get(set as usize).ok_or("set index")?;
                    seen_sets[set as usize] = true;
                    let support = u16::from_le_bytes([lo, hi & 127]);
                    check!(
                        lead != 0
                            && stance != 0
                            && support >> legs == 0
                            && r.predicate
                                == Pred {
                                    sets,
                                    support,
                                    lead,
                                    stance,
                                    valid: hi >= 128
                                },
                        "eligibility"
                    );
                    check!(
                        r.tags == c.tags && r.penalty == ((bits >> 15) & 7) as u8 * 5,
                        "row metadata"
                    );
                    let bytes: &[u8; 32] = self.data[offset..offset + 32].try_into().unwrap();
                    let x = decode::unpack(&l.bb, bytes).ok_or("residual or padding")?;
                    check!(x == r.features, "reconstruction");
                    for (j, v) in x.into_iter().enumerate() {
                        check!(v <= c.gap.lo[j] || v >= c.gap.hi[j], "occupied gap");
                    }
                    bb.include(x);
                    masks |= 1 << code;
                    union |= sets;
                    if r.predicate.valid && sets != 0 {
                        enabled |= 1 << code;
                    }
                    min_pen = min_pen.min(r.penalty);
                    offset += l.stride as usize;
                }
                check!(bb == l.bb && masks == l.present, "leaf summary");

                row += n;
            }
            check!(
                union == c.sets
                    && enabled == c.enabled
                    && min_pen == c.min_pen
                    && used.count_ones() == c.n_pred as u32,
                "clip summary"
            );
            pred += c.n_pred as usize;
            leaf = c.end as usize;
        }
        check!(
            groups.next().is_none()
                && row == source.len()
                && seen.into_iter().all(|v| v)
                && offset == h.bytes as usize
                && leaf == self.leaves.len()
                && pred == self.predicates.len()
                && seen_sets[..self.sets.len()].iter().all(|&v| v),
            "incomplete image"
        );
        Ok(())
    }
}
