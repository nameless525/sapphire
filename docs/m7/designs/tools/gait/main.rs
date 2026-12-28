//! D38 × AK5a creature control. Build: rustc --edition=2021 -O main.rs
//! Run with --bench for host timings only. No data-dependent admission by query.
//! Cook uses transient allocs and immutable 30Hz rows, search uses none.
#![forbid(unsafe_code)]
use std::mem::{size_of, size_of_val};
#[cfg(not(test))]
mod bench;
mod bind;
mod decode;
mod flat;
mod gait;
#[cfg(test)]
mod tests;
type F = [i8; 24];
type Key = (u64, u32);
type Hit = (i32, Key);
const SWITCH: i32 = 18;
const NO: i32 = 24 * 127 * 127 + 35 + SWITCH + 1;
const CAP: usize = 342 * 1024;
const TOTAL: usize = 1536 * 1024;
const DATA: usize = 217_744;
const MAX_LEAVES: u16 = 1152;
const GUARD: usize = 32;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
struct Tag {
    style: u8,
    load: u8,
    direction: u8,
    rig: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Pred {
    sets: u64,
    support: u16,
    valid: bool,
    lead: u8,
    stance: u8,
}
#[derive(Clone, Copy)]
struct Source {
    key: Key,
    features: F,
    weighted: [f64; 24],
    tags: Tag,
    predicate: Pred,
    penalty: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cursor {
    generation: u64,
    rank: u8,
    leaf: u16,
    lane: u8,
    key: Key,
}
#[derive(Clone, Copy, Debug)]
struct Query {
    generation: u64,
    features: F,
    mask: u64,
    tags: Tag,
    required: u16,
    care: u16,
    lead: u8,
    stance: u8,
    active: Option<u64>,
    continuation: Option<Key>,
    cursor: Option<Cursor>,
    only: Option<Key>,
}
#[derive(Default, Clone, Copy, Debug)]
struct Work {
    parents: u64,
    leaves: u64,
    opened: u64,
    filtered: u64,
    scored: u64,
    seed: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Aabb {
    lo: F,
    hi: F,
}
impl Aabb {
    fn new(rows: &[&Source]) -> Self {
        let mut b = Self {
            lo: [63; 24],
            hi: [-64; 24],
        };
        for r in rows {
            b.include(r.features);
        }
        b
    }
    fn include(&mut self, x: F) {
        for (i, v) in x.into_iter().enumerate() {
            self.lo[i] = self.lo[i].min(v);
            self.hi[i] = self.hi[i].max(v);
        }
    }
    fn widths(&self) -> [u8; 24] {
        std::array::from_fn(|i| 8 - (self.hi[i] - self.lo[i]).leading_zeros() as u8)
    }
    fn stride(&self) -> usize {
        self.widths()
            .iter()
            .map(|&x| x as usize)
            .sum::<usize>()
            .div_ceil(8)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Clip {
    bb: Aabb,
    gap: Aabb,
    id: u64,
    sets: u64,
    start: u32,
    tags: Tag,
    first: u16,
    end: u16,
    pred0: u16,
    n_pred: u8,
    min_pen: u8,
    enabled: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Leaf {
    bb: Aabb,
    present: u64,
    offset: u32,
    first: u16,
    n: u8,
    stride: u8,
}
#[repr(C)]
struct Header {
    generation: u64,
    scale: [f32; 24],
    bytes: u32,
    n_rows: u16,
    n_preds: u16,
    n_leaves: u16,
    n_clips: u16,
    n_sets: u16,
    legs: u8,
    version: u8,
    reserved: [u8; 8],
}
#[repr(C, align(64))]
struct Bank {
    h: Header,
    clips: Box<[Clip]>,
    leaves: Box<[Leaf]>,
    predicates: Box<[[u8; 5]]>,
    sets: Box<[u64]>,
    meta: Box<[[u8; 3]]>,
    data: Box<[u8]>,
}
const _: () = {
    assert!(size_of::<Clip>() == 136);
    assert!(size_of::<Leaf>() == 64);
    assert!(size_of::<Header>() == 128);
    assert!(size_of::<Bank>() <= 256);
    // Directory and stream maxima cannot all coexist. Validate their
    // combined extent before binding, then charge the resident allocation.
    assert!(4 * CAP <= TOTAL);
};

/// A clip can stride through the origin without ever planting there.
/// For each axis, retain the endpoints of its widest empty open interval.
/// Any such interval works. Pick the first on equal widths.
fn gap(rows: &[&Source]) -> Aabb {
    let mut occupancy = [0u128; 24];
    for row in rows {
        for (used, x) in occupancy.iter_mut().zip(row.features) {
            *used |= 1u128 << (x + 64);
        }
    }
    let mut gap = Aabb::default();
    for (i, mut bits) in occupancy.into_iter().enumerate() {
        let mut last = bits.trailing_zeros() as i8 - 64;
        let mut pair = (last, last);
        while bits != 0 {
            let x = bits.trailing_zeros() as i8 - 64;
            if x - last > pair.1 - pair.0 {
                pair = (last, x)
            }
            last = x;
            bits &= bits - 1;
        }
        gap.lo[i] = pair.0;
        gap.hi[i] = pair.1;
    }
    gap
}

/// The balanced projection uses only cook-time integers. Partition quality
/// affects bytes and traversal work, never the eligible set or answer.
fn order(rows: &mut [&Source]) {
    if rows.len() <= 5 {
        return;
    }
    let k = rows.len() / 2;
    let d = (0..24)
        .max_by_key(|&i| {
            let (mut sum, mut squares) = (0i64, 0i64);
            for r in rows.iter() {
                let x = r.features[i] as i64;
                sum += x;
                squares += x * x;
            }
            rows.len() as i64 * squares - sum * sum
        })
        .unwrap();
    rows.sort_unstable_by_key(|r| (r.features[d], r.key));
    for _ in 0..4 {
        let avg = |part: &[&Source]| -> [i32; 24] {
            std::array::from_fn(|i| {
                (part.iter().map(|r| i32::from(r.features[i])).sum::<i32>() * 64)
                    / (part.len() as i32)
            })
        };
        let a = avg(&rows[..k]);
        let b = avg(&rows[k..]);
        rows.sort_unstable_by_key(|r| {
            (
                (0..24)
                    .map(|i| i32::from(r.features[i]) * (b[i] - a[i]))
                    .sum::<i32>(),
                r.key,
            )
        });
    }
    let (l, r) = rows.split_at_mut(k);
    order(l);
    order(r);
}

/// Best segmentation of this order, not of all possible permutations.
/// Weight the bytes plus a small charge for scanning long segments.
fn cuts(rows: &[&Source]) -> Vec<(usize, usize)> {
    let n = rows.len();
    let mut best = vec![(usize::MAX, 0); n + 1];
    best[0] = (0, 0);
    for j in 1..=n {
        let mut b = Aabb {
            lo: [63; 24],
            hi: [-64; 24],
        };
        for i in (j.saturating_sub(64)..j).rev() {
            b.include(rows[i].features);
            let len = j - i;
            let price = best[i].0 + 1024 * (64 + len * b.stride()) + 140 * len * len;
            best[j] = best[j].min((price, i));
        }
    }
    let mut segments = Vec::new();
    let mut j = n;
    while j > 0 {
        let i = best[j].1;
        segments.push((i, j));
        j = i;
    }
    segments.reverse();
    segments
}
fn valid(f: &F) -> bool {
    f.iter().all(|&x| (-64..=63).contains(&x))
}
fn scales(legs: usize) -> [f32; 24] {
    let legs = legs.min(8);
    let mut s = [146.; 24];
    s[..legs].fill(64.);
    s[legs..2 * legs].fill(190.);
    s[2 * legs..(3 * legs).min(16)].fill(84.);
    for j in 0..3 {
        s[16 + 2 * j] = 28. / (1 + j) as f32;
        s[17 + 2 * j] = 34. / (1 + j) as f32;
    }
    s[22] = 52.;
    s[23] = 52.;
    s
}
impl Bank {
    fn cook(source: &[Source], generation: u64, legs: usize) -> Result<Self, &'static str> {
        if source.is_empty() || source.len() > 18000 {
            return Err("row count");
        }
        if !matches!(legs, 4 | 6 | 8 | 12) {
            return Err("rig");
        }
        let mut rows: Vec<_> = source.iter().collect();
        rows.sort_unstable_by_key(|r| r.key);
        if rows.windows(2).any(|w| w[0].key == w[1].key) {
            return Err("duplicate key");
        }
        let mut sets: Vec<_> = source.iter().map(|r| r.predicate.sets).collect();
        sets.sort_unstable();
        sets.dedup();
        if sets.len() > 256 {
            return Err("mask count");
        }
        let mut h = Header {
            generation,
            scale: scales(legs),
            bytes: 0,
            n_rows: 0,
            n_preds: 0,
            n_leaves: 0,
            n_clips: 0,
            n_sets: sets.len() as u16,
            legs: legs as u8,
            version: 1,
            reserved: [0; 8],
        };
        let mut clips = Vec::new();
        let mut leaves = Vec::new();
        let mut predicates = Vec::new();
        let mut meta = Vec::with_capacity(rows.len());
        let mut data = vec![0u8; DATA];
        for group in rows.chunk_by_mut(|a, b| a.key.0 == b.key.0) {
            let first = group[0];
            if h.n_clips >= 64 {
                return Err("clip count");
            }
            let mut c = Clip {
                id: first.key.0,
                start: first.key.1,
                tags: first.tags,
                bb: Aabb::new(group),
                first: h.n_leaves,
                pred0: h.n_preds,
                min_pen: u8::MAX,
                ..Clip::default()
            };
            let mut pp: Vec<_> = group.iter().map(|r| r.predicate).collect();
            pp.sort_unstable();
            pp.dedup();
            if pp.len() > 64 {
                return Err("clip predicates");
            }
            if pp.len() + c.pred0 as usize > 2560 {
                return Err("bank predicates");
            }
            c.n_pred = pp.len() as u8;
            for p in &pp {
                if p.lead == 0 || p.stance == 0 || (p.support >> legs) != 0 {
                    return Err("predicate");
                }
                c.sets |= p.sets;
                if p.valid && p.sets != 0 {
                    c.enabled |= 1 << (h.n_preds - c.pred0);
                }
                predicates.push([
                    sets.binary_search(&p.sets).unwrap() as u8,
                    p.support as u8,
                    (p.support >> 8) as u8 | u8::from(p.valid) << 7,
                    p.lead,
                    p.stance,
                ]);
                h.n_preds += 1;
            }
            for r in group.iter() {
                if r.tags != c.tags
                    || r.tags.rig as usize != legs
                    || r.tags.style == 0
                    || r.tags.load == 0
                    || r.tags.direction == 0
                {
                    return Err("clip tags");
                }
                if r.key.1 - c.start > 32767 {
                    return Err("tick span");
                }
                if !valid(&r.features) {
                    return Err("i7 range");
                }
                if r.penalty > 35 || r.penalty % 5 != 0 {
                    return Err("penalty");
                }
                c.min_pen = c.min_pen.min(r.penalty);
            }
            c.gap = gap(group);
            order(group);
            for (i, j) in cuts(group) {
                if h.n_leaves >= MAX_LEAVES {
                    return Err("leaf capacity");
                }
                let slice = &mut group[i..j];
                let bb = Aabb::new(slice);
                let stride = bb.stride();
                let offset = h.bytes as usize;
                if offset + stride * slice.len() + GUARD > data.len() {
                    return Err("byte capacity");
                }
                let mut leaf = Leaf {
                    bb,
                    present: 0,
                    offset: h.bytes,
                    first: h.n_rows,
                    n: slice.len() as u8,
                    stride: stride as u8,
                };
                slice.sort_unstable_by_key(|r| (r.predicate, r.key));
                for r in slice {
                    let idx = pp.binary_search(&r.predicate).unwrap();
                    leaf.present |= 1 << idx;
                    let code =
                        (r.key.1 - c.start) | ((r.penalty as u32 / 5) << 15) | ((idx as u32) << 18);
                    let [a, b, c, _] = code.to_le_bytes();
                    meta.push([a, b, c]);
                    h.n_rows += 1;
                    let o = h.bytes as usize;
                    let mut bit = 0;
                    for (d, w) in bb.widths().iter().enumerate() {
                        let delta = (r.features[d] - bb.lo[d]) as u16;
                        let [low, high] = (delta << (bit & 7)).to_le_bytes();
                        data[o + bit / 8] |= low;
                        data[o + bit / 8 + 1] |= high;
                        bit += *w as usize;
                    }
                    h.bytes += stride as u32;
                }
                leaves.push(leaf);
                h.n_leaves += 1;
            }
            c.end = h.n_leaves;
            clips.push(c);
            h.n_clips += 1;
        }
        data.truncate(h.bytes as usize + GUARD);
        let bank = Self {
            h,
            clips: clips.into_boxed_slice(),
            leaves: leaves.into_boxed_slice(),
            predicates: predicates.into_boxed_slice(),
            sets: sets.into_boxed_slice(),
            meta: meta.into_boxed_slice(),
            data: data.into_boxed_slice(),
        };
        bank.validate(source, generation, legs)?;
        Ok(bank)
    }
    fn used_bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.clips)
            + size_of_val(&*self.leaves)
            + size_of_val(&*self.predicates)
            + size_of_val(&*self.sets)
            + size_of_val(&*self.meta)
            + size_of_val(&*self.data)
    }
    #[inline(always)]
    fn key(&self, c: &Clip, i: usize) -> Key {
        let [a, b, _] = self.meta[i];
        (
            c.id,
            c.start + u32::from(u16::from_le_bytes([a, b]) & 32767),
        )
    }
    #[inline(always)]
    fn eligible(&self, index: usize, q: &Query) -> bool {
        let [s, lo, hi, lead, stance] = self.predicates[index];
        let support = u16::from_le_bytes([lo, hi & 15]);
        (hi & 128 != 0)
            & (lead & q.lead != 0)
            & (stance & q.stance != 0)
            & ((support ^ q.required) & q.care == 0)
            & (self.sets[s as usize] & q.mask != 0)
    }
    #[inline(always)]
    fn penalty(&self, c: &Clip, i: usize, q: &Query) -> Option<i32> {
        let [_, b, d] = self.meta[i];
        if !self.eligible(c.pred0 as usize + (d >> 2) as usize, q)
            || q.only.is_some_and(|k| k != self.key(c, i))
        {
            return None;
        }
        Some(
            i32::from((b >> 7) | ((d & 3) << 1)) * 5
                + if q.active == Some(c.id) { 0 } else { SWITCH },
        )
    }
    /// A bit denotes one entire eligibility predicate, including the full
    /// support pattern. The exact transfer key remains a per-row condition.
    #[inline(always)]
    fn live(&self, c: &Clip, q: &Query) -> u64 {
        if q.mask == u64::MAX && q.care == 0 && q.lead == 255 && q.stance == 255 {
            return c.enabled;
        }
        let mut bits = 0u64;
        for j in 0..c.n_pred {
            bits |= u64::from(self.eligible(c.pred0 as usize + j as usize, q)) << j;
        }
        bits
    }
    #[inline(always)]
    fn compatible(&self, c: &Clip, q: &Query) -> bool {
        c.sets & q.mask != 0
            && c.tags.rig == q.tags.rig
            && c.tags.style & q.tags.style != 0
            && c.tags.load & q.tags.load != 0
            && c.tags.direction & q.tags.direction != 0
            && q.only.is_none_or(|key| key.0 == c.id)
    }
    #[inline(always)]
    fn bytes(&self, l: &Leaf, lane: usize) -> &[u8; 32] {
        let offset = l.offset as usize + lane * l.stride as usize;
        self.data[offset..offset + 32].try_into().unwrap()
    }
    fn search(&self, q: &Query, w: &mut Work) -> Option<(Hit, Cursor)> {
        self.visit::<true>(q, w)
    }
    // Keep both bound variants on the same scoring loop. Inlining each
    // traversal into its parent queue made the inner decode much slower.
    #[inline(never)]
    fn traverse(
        &self,
        q: &Query,
        w: &mut Work,
        parents: &[i32],
        mut next: Option<Cursor>,
        skip: usize,
        mut best: Hit,
    ) -> Option<(Hit, Cursor)> {
        for &entry in parents {
            let lower = entry >> 6;
            let rank = (entry & 63) as u8;
            let c = &self.clips[rank as usize];
            // Rank ascends by persistent ID. A lower bound paired with this
            // clip's first tick bounds every remaining key in the sorted queue.
            if (lower, (c.id, c.start)) >= best {
                break;
            }
            let p = i32::from(c.min_pen) + if q.active == Some(c.id) { 0 } else { SWITCH };
            let live = self.live(c, q);
            if live == 0 {
                continue;
            }
            let switch = if q.active == Some(c.id) { 0 } else { SWITCH };
            for li in c.first..c.end {
                let l = &self.leaves[li as usize];
                if l.present & live == 0 {
                    continue;
                }
                w.leaves += 1;
                let lb = decode::bound(&l.bb, &q.features).max(lower - p);
                if lb + p > best.0 {
                    continue;
                }
                w.opened += 1;
                let plan = decode::Plan::new(&l.bb, &q.features);
                for lane in 0..l.n as usize {
                    let i = l.first as usize + lane;
                    if i == skip {
                        continue;
                    }
                    w.filtered += 1;
                    let [_, b, d] = self.meta[i];
                    if (live >> (d >> 2)) & 1 == 0 || q.only.is_some_and(|k| k != self.key(c, i)) {
                        continue;
                    }
                    let pen = i32::from((b >> 7) | ((d & 3) << 1)) * 5 + switch;
                    if lb + pen > best.0 {
                        continue;
                    }
                    w.scored += 1;
                    let cost = pen + plan.score(self.bytes(l, lane));
                    if cost > best.0 {
                        continue;
                    }
                    let key = self.key(c, i);
                    if (cost, key) < best {
                        best = (cost, key);
                        next = Some(Cursor {
                            generation: self.h.generation,
                            rank,
                            leaf: li,
                            lane: lane as u8,
                            key,
                        });
                    }
                }
            }
        }
        next.map(|cur| (best, cur))
    }
    fn visit<const GAPS: bool>(&self, q: &Query, w: &mut Work) -> Option<(Hit, Cursor)> {
        if !valid(&q.features) || q.generation != self.h.generation || q.mask == 0 {
            return None;
        }
        let mut best = (NO, (u64::MAX, u32::MAX));
        let mut next = None;
        let mut skip = usize::MAX;
        if let Some(cur) = q.cursor {
            if cur.generation == q.generation
                && cur.rank < self.h.n_clips as u8
                && q.active == Some(cur.key.0)
                && q.continuation == Some(cur.key)
            {
                let c = &self.clips[cur.rank as usize];
                if self.compatible(c, q) && (c.first..c.end).contains(&cur.leaf) {
                    let l = &self.leaves[cur.leaf as usize];
                    let i = l.first as usize + cur.lane as usize;
                    if cur.lane < l.n && self.key(c, i) == cur.key {
                        if let Some(p) = self.penalty(c, i, q) {
                            let plan = decode::Plan::new(&l.bb, &q.features);
                            best = (p + plan.score(self.bytes(l, cur.lane as usize)), cur.key);
                            next = Some(cur);
                            skip = i;
                            w.seed += 1;
                            w.scored += 1;
                        }
                    }
                }
            }
        }
        // Parent bounds order work only. Equal lower scores can win on source ID.
        let mut parents = [0i32; 64];
        let mut n = 0;
        for (rank, c) in self.clips[..self.h.n_clips as usize].iter().enumerate() {
            if !self.compatible(c, q) {
                continue;
            }
            w.parents += 1;
            let p = i32::from(c.min_pen) + if q.active == Some(c.id) { 0 } else { SWITCH };
            let lower = if GAPS {
                decode::split_bound(c, &q.features)
            } else {
                decode::bound(&c.bb, &q.features)
            } + p;
            if lower <= best.0 {
                parents[n] = (lower << 6) | rank as i32;
                n += 1;
            }
        }
        parents[..n].sort_unstable();
        self.traverse(q, w, &parents[..n], next, skip, best)
    }
}
mod checks;
#[cfg(not(test))]
fn main() {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, None) => checks::run(false, false),
        (Some(arg), None) if arg == "--report" => checks::run(true, false),
        (Some(arg), None) if arg == "--bench" => checks::run(true, true),
        _ => {
            eprintln!("usage: gait [--report | --bench]");
            std::process::exit(2)
        }
    }
}
