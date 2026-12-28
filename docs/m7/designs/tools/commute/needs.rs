//! The immutable 1.4 MB test witness is separate from paid runtime state.
//! Rates are shared, opening bars are individual. The narrowest opening
//! margin is larger than any displacement, so no residual can clip.
use crate::booking::{A, QUAY, RANK, RIDGE};
use crate::index::{Census, JOBS, N, SEED};
use crate::{DAY, START};
use alarms::{Group, Plan};
use life_time::{Band, Needs, Segment};
use world::polities_society_camp::splitmix64_hash;

pub const PERIODIC: [Segment; 3] = [
    Segment {
        seconds: 1500,
        rate: [-1, -2, -1, 1, 1, -1, 1],
    },
    Segment {
        seconds: 1500,
        rate: [1, 2, 1, -1, -1, 1, -1],
    },
    Segment {
        seconds: 600,
        rate: [0; 7],
    },
];
const A_ENERGY: u16 = 84 * 256 + 36;
pub const TEST_DATE: u64 = START + 4 * DAY + 1500;
pub const ARMED: u64 = TEST_DATE - 1500;
pub const RESTED: u16 = A_ENERGY - 3_000;
pub fn guard(low: u16) -> [Band; 7] {
    let mut b = [Band { lo: 1, hi: 65_279 }; 7];
    b[1].lo = low;
    b
}
pub fn opening(cid: u32) -> Needs {
    let h = splitmix64_hash([SEED, cid as u64, 0x4e45454453]);
    let mut q = std::array::from_fn(|i| {
        let byte = 96 + ((h >> (6 * i)) & 63) as u16;
        byte * 256 + 17 + 19 * i as u16
    });
    if cid == A {
        q[1] = A_ENERGY;
    }
    q
}

pub fn witness(index: &Census) -> Vec<Needs> {
    let mut q = Vec::with_capacity(N);
    for j in 0..JOBS {
        for r in 0..index.total(j) {
            q.push(opening(index.resolve(j, r).unwrap()));
        }
    }
    assert_eq!(q.len(), N);
    q
}

#[derive(Clone, Debug, Copy, Eq, PartialEq)]
pub struct Range<'a> {
    pub start: usize,
    pub group: Group<'a>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bars<'a> {
    pub rows: [Vec<Range<'a>>; JOBS],
    pub queries: u64,
    pub hits: u64,
    pub tied_checks: u64,
}
impl<'a> Bars<'a> {
    pub fn new(index: &Census, source: &'a [Needs]) -> Self {
        let mut pos = 0;
        let rows = std::array::from_fn(|j| {
            let mut v = Vec::with_capacity(6);
            let mut start = 0;
            for t in 0..4 {
                let n = index.count(t, j);
                let group = Group::new(START, &source[pos..pos + n]).unwrap();
                assert!(group.common_residuals().is_some());
                v.push(Range { start, group });
                start += n;
                pos += n;
            }
            v
        });
        assert_eq!(pos, source.len());
        Self {
            rows,
            queries: 0,
            hits: 0,
            tied_checks: 0,
        }
    }

    /// Group work stops at the appointment. An armed, tied low-energy
    /// observation names an individual. Authorization remains with the owner.
    pub fn project(&mut self, job: usize, through: u64, plan: &Plan<'_>) -> Option<usize> {
        let mut alarm = None;
        for r in &mut self.rows[job] {
            let (next, e) = r.group.project_prepared(plan, START, through).unwrap();
            assert_eq!((e.at, e.split), (through, 0));
            assert!(next.common_residuals().is_some());
            self.queries += 1;
            if e.hit != 0 {
                self.tied_checks += next.len() as u64;
                for (i, mask) in next.ties() {
                    assert_eq!((through, job, mask), (TEST_DATE, QUAY, 2));
                    assert!(alarm.replace(r.start + i).is_none());
                    self.hits += 1;
                }
            }
            r.group = next;
        }
        alarm
    }

    /// Rebuild only the four affected ranks from their exact prior states.
    /// An arrival at an earlier wave must not use a peer's opening bars.
    pub fn switch(&mut self) {
        let mut slots = [0; 4];
        for (i, (job, rank)) in [(QUAY, RANK), (RIDGE, 51), (27, 1189), (37, 1168)]
            .into_iter()
            .enumerate()
        {
            let rows = &mut self.rows[job];
            let k = rows
                .iter()
                .position(|r| rank >= r.start && rank < r.start + r.group.len())
                .unwrap();
            let r = rows.remove(k);
            let x = rank - r.start;
            let n = r.group.len();
            if x + 1 < n {
                rows.insert(
                    k,
                    Range {
                        start: rank + 1,
                        group: r.group.subset(x + 1..n).unwrap(),
                    },
                );
            }
            rows.insert(
                k,
                Range {
                    start: rank,
                    group: r.group.subset(x..x + 1).unwrap(),
                },
            );
            if x > 0 {
                rows.insert(
                    k,
                    Range {
                        start: r.start,
                        group: r.group.subset(0..x).unwrap(),
                    },
                );
            }
            slots[i] = k + usize::from(x > 0);
        }
        let (low, high) = self.rows.split_at_mut(RIDGE);
        std::mem::swap(&mut low[QUAY][slots[0]].group, &mut high[0][slots[1]].group);
    }
}
