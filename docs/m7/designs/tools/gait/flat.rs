//! A direct, uncompressed i7 timing control. Compact source rows in
//! ascending clip/tick order, homogeneous tags hoisted outside the scan.
//! No floating point, fixture lookup, counters per axis or index readback.
use super::*;
#[repr(C)]
struct Row {
    features: F,
    tick: u32,
    predicate: u16,
    penalty: u8,
}
#[repr(C)]
struct Span {
    clip: u64,
    sets: u64,
    tags: Tag,
    start: u16,
    end: u16,
}

pub(super) struct Flat {
    generation: u64,
    spans: Box<[Span]>,
    predicates: Box<[Pred]>,
    rows: Box<[Row]>,
}

impl Flat {
    // Input has passed the same domain and shape checks as the candidate.
    pub(super) fn new(source: &[Source], generation: u64) -> Self {
        let mut sorted: Vec<_> = source.iter().collect();
        sorted.sort_unstable_by_key(|r| r.key);
        let mut predicates: Vec<_> = source.iter().map(|r| r.predicate).collect();
        predicates.sort_unstable();
        predicates.dedup();
        let mut spans = Vec::new();
        let mut rows = Vec::with_capacity(source.len());
        for group in sorted.chunk_by(|r, s| r.key.0 == s.key.0) {
            let start = rows.len() as u16;
            let mut sets = 0;
            for r in group {
                sets |= r.predicate.sets;
                rows.push(Row {
                    features: r.features,
                    tick: r.key.1,
                    penalty: r.penalty,
                    predicate: predicates.binary_search(&r.predicate).unwrap() as u16,
                });
            }
            spans.push(Span {
                clip: group[0].key.0,
                tags: group[0].tags,
                sets,
                start,
                end: rows.len() as u16,
            });
        }
        Self {
            generation,
            rows: rows.into_boxed_slice(),
            predicates: predicates.into_boxed_slice(),
            spans: spans.into_boxed_slice(),
        }
    }
    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.spans)
            + size_of_val(&*self.rows)
            + size_of_val(&*self.predicates)
    }
    pub(super) fn search(&self, q: &Query) -> Option<Hit> {
        if !valid(&q.features) || q.generation != self.generation {
            return None;
        }
        let mut cost = i32::MAX;
        let mut key = (0, 0);
        for s in &self.spans {
            if s.tags.rig != q.tags.rig
                || s.tags.style & q.tags.style == 0
                || s.tags.load & q.tags.load == 0
                || s.tags.direction & q.tags.direction == 0
                || s.sets & q.mask == 0
                || q.only.is_some_and(|k| k.0 != s.clip)
            {
                continue;
            }
            let switch = if Some(s.clip) == q.active { 0 } else { SWITCH };
            for row in &self.rows[s.start as usize..s.end as usize] {
                let p = self.predicates[row.predicate as usize];
                if !p.valid
                    || p.sets & q.mask == 0
                    || p.lead & q.lead == 0
                    || p.stance & q.stance == 0
                    || (p.support ^ q.required) & q.care != 0
                    || q.only.is_some_and(|k| k.1 != row.tick)
                {
                    continue;
                }
                let mut score = i32::from(row.penalty) + switch;
                if score >= cost {
                    continue;
                }
                for j in 0..24 {
                    let v = i32::from(row.features[j]) - i32::from(q.features[j]);
                    score += v * v;
                }
                if score < cost {
                    cost = score;
                    key = (s.clip, row.tick)
                }
            }
        }
        (cost < i32::MAX).then_some((cost, key))
    }
}
