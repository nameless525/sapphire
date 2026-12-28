//! Compact variant for exactly this shared, zero-drift, unclipped recipe.
//! The 100,000 explicit bars in needs.rs belong to the differential oracle.
//! W15 founder ID, the signed recipe and current shift recover all seven lanes.
use crate::booking::{QUAY, RANK, RIDGE};
use crate::index::{decode, founder_job, residents, Census, JOBS};
use crate::needs::{opening, TEST_DATE};
use crate::START;
use alarms::{Group, Plan};
use life_time::Needs;
use std::mem::size_of;

const COOKED: usize = 4 * JOBS + 10;
const NORMAL: u16 = 1;
// Founding intervals followed by the two or three children needed on
// the only four posting splits. The last two named places are at an edge.
const PINS: [(usize, usize, usize, usize); 4] = [
    (QUAY, 0, RANK, 256),
    (RIDGE, 0, 51, 259),
    (27, 3, 1189, 262),
    (37, 3, 1168, 264),
];

pub(crate) fn planned(job: usize, changed: bool) -> u32 {
    let extra = match job {
        QUAY | RIDGE => 2,
        27 | 37 => 1,
        _ => 0,
    };
    4 + if changed { extra } else { 0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
struct Limits {
    low: [u8; 7],
    high: [u8; 7],
    n: u16,
    first: u16,
    second: u8,
}
const EMPTY: Limits = Limits {
    low: [255; 7],
    high: [0; 7],
    n: 0,
    first: 0,
    second: 255,
};
impl Limits {
    fn feed(&mut self, q: Needs) {
        let energy = (q[1] >> 8) as u8;
        if energy < self.low[1] {
            self.second = self.low[1];
            self.first = self.n;
        } else {
            self.second = self.second.min(energy);
        }
        for i in 0..7 {
            assert_eq!(q[i] as u8, residual(i) as u8);
            let h = (q[i] >> 8) as u8;
            self.low[i] = self.low[i].min(h);
            self.high[i] = self.high[i].max(h);
        }
        self.n += 1;
    }
    fn endpoints(&self, shift: u16) -> [Needs; 2] {
        [self.low, self.high].map(|h| {
            apply(
                std::array::from_fn(|i| u16::from(h[i]) * 256 + residual(i)),
                shift,
            )
        })
    }
    fn sole_alarm(&self, shift: u16, threshold: u16) -> Result<usize, &'static str> {
        let energy = |byte| u16::from(byte) * 256 + residual(1) - 2 * shift;
        if energy(self.low[1]) >= threshold || energy(self.second) < threshold {
            return Err("not a unique funded withdrawal");
        }
        Ok(self.first as usize)
    }
}

fn residual(i: usize) -> u16 {
    17 + 19 * i as u16
}
fn apply(q: Needs, s: u16) -> Needs {
    assert!(s <= 1_500);
    [
        q[0] - s,
        q[1] - 2 * s,
        q[2] - s,
        q[3] + s,
        q[4] + s,
        q[5] - s,
        q[6] + s,
    ]
}

#[derive(Debug, Eq, PartialEq)]
pub struct Anchors([Limits; COOKED]);
const _: () = assert!(size_of::<Limits>() == 20 && size_of::<Anchors>() == 5_320);
impl Anchors {
    /// Cook before issuance. One extra complete W15 founder pass and
    /// 100,000 deterministic opening evaluations. No persistent ID array.
    pub fn build(index: &Census) -> Self {
        let mut r = [EMPTY; COOKED];
        let mut ranks = [0; JOBS];
        for id in residents() {
            Self::feed(&mut r, &mut ranks, id, founder_job(id));
        }
        Self::finish(index, r, ranks)
    }
    /// Build both immutable tables and the twelve hot identities in one
    /// ordered pass. The independent validation still pays another pass.
    pub fn fused() -> (Census, Self) {
        let mut r = [EMPTY; COOKED];
        let mut ranks = [0; JOBS];
        let fixed = PINS.map(|(j, _, rank, _)| (j, rank));
        let index = Census::cook(false, Some(fixed), |id, j| {
            Self::feed(&mut r, &mut ranks, id, j);
        });
        let anchors = Self::finish(&index, r, ranks);
        (index, anchors)
    }
    fn feed(r: &mut [Limits; COOKED], ranks: &mut [usize; JOBS], id: u32, j: usize) {
        let (t, _) = decode(id).unwrap();

        let origin = opening(id);
        r[4 * j + t].feed(origin);
        for (job, cohort, split, start) in PINS {
            if (job, cohort) == (j, t) {
                let child = if ranks[j] < split {
                    0
                } else {
                    usize::from(t == 0) + usize::from(ranks[j] > split)
                };
                r[start + child].feed(origin);
            }
        }
        ranks[j] += 1;
    }

    fn finish(index: &Census, r: [Limits; COOKED], ranks: [usize; JOBS]) -> Self {
        for j in 0..JOBS {
            assert_eq!(ranks[j], index.total(j));
            for t in 0..4 {
                assert_eq!(usize::from(r[4 * j + t].n), index.count(t, j));
            }
        }
        for l in &r {
            assert!((1..=1024).contains(&l.n));
            assert!(l.low.iter().all(|&v| v >= 84) && l.high.iter().all(|&v| v <= 159));
        }
        for (job, t, split, start) in PINS {
            let left = (0..t).map(|s| index.count(s, job)).sum::<usize>();
            let k = usize::from(t == 0);
            assert_eq!(left + if k != 0 { r[start].n as usize } else { 0 }, split);
            assert_eq!(r[start + k].n, 1);
            assert_eq!(
                r[start..start + k + 2].iter().map(|c| c.n).sum::<u16>(),
                r[4 * job + t].n
            );
        }
        Self(r)
    }
    pub fn preflight(&self, threshold: u16) -> bool {
        // Only the first cell of the quay can cross the tightened band.
        // A legitimate second tied crossing needs another authorized plan.
        for t in 0..4 {
            let l = &self.0[4 * QUAY + t];
            let q = l.endpoints(1500)[0][1];
            if q < threshold
                && (t != 0 || l.sole_alarm(1500, threshold) != Ok(RANK) || q + 2 < threshold)
            {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Eq, PartialEq, Default, Clone, Copy)]
#[repr(C)]
struct Cell {
    at: u64,
    source: u16,
    start: u16,
    shift: u16,
    threshold: u16,
}
const _: () = assert!(size_of::<Cell>() == 16);
impl Cell {
    fn advance(
        &mut self,
        l: &Limits,
        through: u64,
        plan: &Plan<'_>,
        threshold: u16,
    ) -> Option<usize> {
        // These two synthetic vectors certify guards on independent lanes.
        // They are neither actor identities nor eligible passengers.
        let bounds = l.endpoints(self.shift);
        let g = Group::new(self.at, &bounds).unwrap();
        let (out, event) = g.project_prepared(plan, START, through).unwrap();
        assert_eq!(event.at, through);
        let low = out.needs(0).unwrap();
        let shift = u16::from(l.low[0]) * 256 + residual(0) - low[0];
        assert_eq!(l.endpoints(shift), [low, out.needs(1).unwrap()]);
        let hit = if event.hit != 0 {
            assert_eq!((through, event.hit), (TEST_DATE, 2));
            Some(usize::from(self.start) + l.sole_alarm(shift, threshold).unwrap())
        } else {
            None
        };
        self.at = through;
        self.shift = shift;
        self.threshold = threshold;
        hit
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Commuters<'a> {
    cells: [[Cell; 6]; JOBS],
    anchors: &'a Anchors,
    pub queries: u64,
    pub hits: u64,
}

impl<'a> Commuters<'a> {
    pub fn new(anchors: &'a Anchors) -> Self {
        let cells = std::array::from_fn(|j| {
            let mut out = [Cell::default(); 6];
            let mut start = 0;
            for t in 0..4 {
                let source = 4 * j + t;
                out[t] = Cell {
                    at: START,
                    start,
                    source: source as u16,
                    shift: 0,
                    threshold: NORMAL,
                };
                start += anchors.0[source].n;
            }
            out
        });
        Self {
            cells,
            anchors,
            queries: 0,
            hits: 0,
        }
    }

    pub fn project(
        &mut self,
        j: usize,
        through: u64,
        plan: &Plan<'_>,
        threshold: u16,
    ) -> Option<usize> {
        let mut alarm = None;
        for c in &mut self.cells[j] {
            if c.at == 0 {
                break;
            }
            let l = &self.anchors.0[c.source as usize];
            if let Some(i) = c.advance(l, through, plan, threshold) {
                assert!(alarm.replace(i).is_none());
                self.hits += 1;
            }
            self.queries += 1;
        }
        alarm
    }

    /// Input identity is checked by the caller against the confirmed cut.
    /// This rank path is also used for the complete differential sweep.
    pub fn read(&self, j: usize, r: usize, person: u32) -> Option<(u64, Needs, u8)> {
        for c in self.cells.get(j)? {
            if c.at == 0 {
                break;
            }
            let source = self.anchors.0.get(c.source as usize)?;
            if r >= usize::from(c.start) && r < usize::from(c.start + source.n) {
                let q = apply(opening(person), c.shift);
                return Some((c.at, q, 2 * u8::from(q[1] < c.threshold)));
            }
        }
        None
    }

    pub fn switch(&mut self) {
        for (j, t, _, child) in PINS {
            let old = self.cells[j];
            let mut fresh = [Cell::default(); 6];
            let mut next = 0;
            for (k, c) in old[..4].iter().enumerate() {
                assert_eq!(c.source as usize, 4 * j + k);
                if k == t {
                    let mut start = c.start;
                    for source in child..child + 2 + usize::from(t == 0) {
                        fresh[next] = Cell {
                            start,
                            source: source as u16,
                            ..*c
                        };
                        start += self.anchors.0[source].n;
                        next += 1;
                    }
                } else {
                    fresh[next] = *c;
                    next += 1;
                }
            }
            self.cells[j] = fresh;
        }
        let a = self.cells[QUAY][1];
        let b = self.cells[RIDGE][1];
        self.cells[QUAY][1] = Cell {
            start: a.start,
            ..b
        };
        self.cells[RIDGE][1] = Cell {
            start: b.start,
            ..a
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::needs::RESTED;

    #[test]
    fn only_one_armed_interior_rank() {
        let index = Census::compact();
        let mut anchors = Anchors::build(&index);
        assert!(anchors.preflight(RESTED + 1));
        assert!(anchors.preflight(RESTED));
        assert!(!anchors.preflight(RESTED + 3)); // first hit would be earlier
        anchors.0[4 * QUAY].second = 84;
        assert!(!anchors.preflight(RESTED + 1)); // simultaneous second withdrawal
    }
}
