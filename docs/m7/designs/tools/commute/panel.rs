//! Pure simultaneous ID reads on one immutable career and founding.
//! No sequential hooks, cross-slot changes or pending effects can enter.
use crate::booking::{Positions, CREW};
use crate::index::{decode, founder_job, id, Census, JOBS, LENGTH};
use std::mem::size_of;

pub const REQUESTS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
#[repr(C)]
pub struct Place {
    pub job: u16,
    pub rank: u16,
}
impl Place {
    pub fn from_pair(pair: (usize, usize)) -> Self {
        Self {
            job: pair.0.try_into().unwrap(),
            rank: pair.1.try_into().unwrap(),
        }
    }
}
const _: () = assert!(size_of::<Place>() == 4);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub struct Cost {
    pub pages: u16,
    pub labels: u32,
    pub comparisons: u32,
    pub misses: u16,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    TooMany,
    Unknown,
    Budget(Cost),
}

#[derive(Debug, Eq, PartialEq)]
pub struct Answers {
    rows: [Place; REQUESTS],
    len: u16,
    pub cost: Cost,
}
impl Answers {
    pub fn entries(&self) -> &[Place] {
        &self.rows[..usize::from(self.len)]
    }
}

pub fn together(
    index: &Census,
    roles: &Positions,
    ids: &[u32],
    budget: u32,
) -> Result<Answers, Reject> {
    if ids.len() > REQUESTS {
        return Err(Reject::TooMany);
    }
    let mut result = Answers {
        rows: [Place::default(); REQUESTS],
        len: ids.len() as u16,
        cost: Cost::default(),
    };
    let mut mapped = [0u32; REQUESTS];
    let mut order = [0u8; REQUESTS];
    for (i, &key) in ids.iter().enumerate() {
        let founder = roles.peer(key);
        decode(founder).ok_or(Reject::Unknown)?;
        if let Some(pair) = index.pinned(founder) {
            result.rows[i] = Place::from_pair(pair);
        } else {
            mapped[i] = founder;
            order[result.cost.misses as usize] = i as u8;
            result.cost.misses += 1;
        }
    }
    let order = &mut order[..result.cost.misses as usize];
    order.sort_unstable_by(|&a, &b| {
        result.cost.comparisons += 1;
        mapped[a as usize].cmp(&mapped[b as usize])
    });

    // Cohort starts are aligned to 32,768. A raw ID's low eleven bits
    // are therefore its exact offset within the 2,048-label page.
    let mut previous = 0u32;
    for &i in order.iter() {
        let key = mapped[i as usize];
        if previous >> 11 != key >> 11 {
            result.cost.pages += 1;
            result.cost.labels += 1 + (key & 2047);
        } else {
            result.cost.labels += key - previous;
        }
        previous = key;
    }
    // Sorting and hot probes are already paid. Do not start the founder
    // scan, or publish even a hot answer, if the cold allowance is short.
    if result.cost.labels > budget {
        return Err(Reject::Budget(result.cost));
    }

    let mut page = 0;
    let mut next = 0;
    let mut ranks = [0u16; JOBS];
    let mut last = Place::default();
    let mut visited = 0;
    for &i in order.iter() {
        let key = mapped[i as usize];
        let (cohort, offset) = decode(key).unwrap();
        if page != key >> 11 {
            page = key >> 11;
            next = (offset / 2048) * 2048;
            ranks = index.before(cohort, offset / 2048);
        }
        let first = next;
        while next <= offset {
            let job = founder_job(id(cohort, next));
            if next == offset {
                let preceding = (0..cohort).map(|t| index.count(t, job)).sum::<usize>();
                last = Place::from_pair((job, preceding + usize::from(ranks[job])));
            }
            ranks[job] += 1;
            next += 1;
        }
        // A duplicate reads 'last' with zero new evaluations.
        index.bill(next - first, 0);
        visited += next - first;
        result.rows[i as usize] = last;
    }
    assert_eq!(visited, result.cost.labels as usize);
    Ok(result)
}

// All three fixtures have the same fixed reader width. A coprime
// permutation prevents an already-sorted best case.
pub fn controls() -> [[u32; REQUESTS]; 3] {
    let named = std::array::from_fn(|i| CREW[i % 4]);
    let local = std::array::from_fn(|i| id(1, 1984 + (37 * i) % 64));
    let mut raw = [0; REQUESTS];
    let mut count = 0;
    for t in 0..4 {
        for start in (0..LENGTH[t]).step_by(2048) {
            raw[count] = id(t, (start + 2048).min(LENGTH[t]) - 1);
            count += 1;
        }
    }
    assert_eq!(count, 50);
    for i in 0..14 {
        raw[50 + i] = id(1, i * 2048 + 2046);
    }
    let dispersed = std::array::from_fn(|i| raw[(37 * i) % 64]);
    [named, local, dispersed]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::booking::{exchange, Layout};
    use crate::cohorts::Anchors;
    use crate::index::residents;

    fn same(index: &Census, roles: &Positions, ids: &[u32], budget: u32) -> Cost {
        let output = together(index, roles, ids, budget).unwrap();
        let individual = ids
            .iter()
            .map(|&cid| Place::from_pair(roles.locate(index, cid).unwrap()))
            .collect::<Vec<_>>();
        assert_eq!(output.entries(), individual);
        if output.cost.labels > 0 {
            let old = index.meter();
            assert_eq!(
                together(index, roles, ids, output.cost.labels - 1),
                Err(Reject::Budget(output.cost))
            );
            assert_eq!(old.labels, index.meter().labels);
        }
        output.cost
    }

    #[test]
    fn price_before_rebuilding_the_first_cold_label() {
        let (index, _) = Anchors::fused();
        let old = Positions::default();
        let mut layout = std::array::from_fn(|j| Layout::build(&index, j, 1, 0).unwrap());
        let post = exchange(&index, &old, &mut layout, 1_800_001).unwrap();
        let [named, local, spread] = controls();
        for roles in [&old, &post] {
            assert_eq!(same(&index, roles, &named, 0).misses, 0);
            let a = same(&index, roles, &local, 2048);
            let b = same(&index, roles, &spread, 100_000);
            assert_eq!((a.pages, a.labels, a.misses), (1, 2048, 64));
            assert_eq!((b.pages, b.labels, b.misses), (50, 100_000, 64));
            let mut mixed = local;
            mixed[0] = CREW[0];
            mixed[2] = mixed[3];
            assert_eq!(same(&index, roles, &mixed, 2048).misses, 63);
            assert_eq!(same(&index, roles, &[], 0), Cost::default());
            assert_eq!(together(&index, roles, &[0], 2048), Err(Reject::Unknown));
            assert_eq!(
                together(&index, roles, &[CREW[0]; 65], 2048),
                Err(Reject::TooMany)
            );
        }
        let direct = Census::build();
        let people = residents().collect::<Vec<_>>();
        for batch in people.chunks(64) {
            let actual = together(&index, &post, batch, 100_000).unwrap();
            for (&p, &cid) in actual.entries().iter().zip(batch) {
                assert_eq!(p, Place::from_pair(post.locate(&direct, cid).unwrap()));
            }
        }
    }
}
