//! Keep one in sixteen frontiers of the FIFO prefix grid. Each launch
//! increases i+j by exactly one. A hold does not change that sum.
use crate::motion::{CLEAR, STEP};
use crate::plan::{Cell, Gate, Offer, Source, Tick, EMPTY, K, N};

type Point = [Cell; K + 1];
const NONE: Point = [EMPTY; K + 1];
const B: usize = 16;
const fn tri(d: usize) -> usize {
    d * (d + 1) / 2
}
const fn bases() -> [usize; 2 * N / B + 1] {
    let mut out = [0; 2 * N / B + 1];
    let mut p = 1;
    while p < out.len() - 1 {
        let q = p * B;
        out[p + 1] = out[p] + 1 + if q <= N { q } else { 2 * N - q };
        p += 1;
    }
    out
}
const BASE: [usize; 2 * N / B + 1] = bases();
const SAVED: usize = BASE[2 * N / B];

pub struct Work {
    saved: [Point; SAVED],
    live: [Point; tri(B)],
}
const _: () = assert!(std::mem::size_of::<Work>() == 4788 && tri(B) >= N + 2);

pub struct Strip<'a> {
    offer: Offer<'a>,
    root: [usize; 2],
    lag: [[Tick; N]; 2],
    work: &'a mut Work,
}

fn offset(q: usize, i: usize) -> usize {
    debug_assert!(q > 0 && q < 2 * N && q % B == 0);
    BASE[q / B] + i - q.saturating_sub(N)
}

// Compute the three hold counts together from the adjacent prefix cells.
// Inside this kernel any negative limit fails the same release test.
fn point(o: Offer<'_>, ab: [usize; 2], next: [Point; 2], last: bool) -> Point {
    let mut current = NONE;
    let mut drain = Tick::MAX;
    for k in 0..=o.holds {
        let mut u = EMPTY;
        for side in 0..2 {
            let Some(head) = o.lines[side].get(ab[side]) else {
                continue;
            };
            let mut bound = drain.min(head.deadline);
            if !last {
                let [same, other] = if side == 0 {
                    next[side][k].0
                } else {
                    let [x, y] = next[side][k].0;
                    [y, x]
                };
                let lag = o.lines[side].get(ab[side] + 1).map_or(0, |n| n.lag);
                let best = (Tick::from(same) - STEP - lag).max(Tick::from(other) - CLEAR);
                bound = bound.min(best);
                if k > 0 {
                    let [x, y] = next[side][k - 1].0;
                    bound = bound.min(Tick::from(x.max(y)) - o.duration - CLEAR);
                }
            }
            if head.release <= bound {
                u.0[side] = bound as i16;
            }
        }
        current[k] = u;
        drain = Tick::from(u.0[0].max(u.0[1])) - o.duration;
    }
    current
}

impl Work {
    pub fn new() -> Self {
        Self {
            saved: [NONE; SAVED],
            live: [NONE; tri(B)],
        }
    }

    pub fn open<'a>(&'a mut self, o: Offer<'a>) -> Result<Option<Gate<Strip<'a>>>, &'static str> {
        o.checked_len()?;
        let [a, b] = o.shape();
        // The right child is the old slot i. The left child is the
        // untouched i+1. Read in ascending i and overwrite in place.
        for q in (B..a + b).rev() {
            for i in q.saturating_sub(b)..=a.min(q) {
                let v = point(
                    o,
                    [i, q - i],
                    [self.live[i + 1], self.live[i]],
                    q + 1 == a + b,
                );
                if q % B == 0 {
                    self.saved[offset(q, i)] = v;
                }
                self.live[i] = v;
            }
        }
        let mut strip = Strip {
            offer: o,
            root: [0; 2],
            lag: o.prefix(),
            work: self,
        };
        strip.advance([0; 2]);
        Ok(Gate::open(strip))
    }
}

impl Source for Strip<'_> {
    fn offer(&self) -> Offer<'_> {
        self.offer
    }
    fn lag(&self, side: usize, j: usize) -> Tick {
        self.lag[side][j]
    }
    fn limits(&self, ab: [usize; 2], k: usize) -> Cell {
        let i = ab[0] - self.root[0];
        let j = ab[1] - self.root[1];
        self.work.live[tri(i + j) + i][k]
    }

    // Rebuild only the next 16 launch decisions' possible prefixes. Clip
    // to the true rectangle. The terminal is implicit, even on a checkpoint.
    fn advance(&mut self, ab: [usize; 2]) {
        let q = ab[0] + ab[1];
        if q % B != 0 {
            return;
        }
        self.root = ab;
        let [a, b] = self.offer.shape();
        for d in (0..B.min(a + b - q)).rev() {
            let child_q = q + d + 1;
            let last = child_q == a + b;
            for x in d.saturating_sub(b - ab[1])..=d.min(a - ab[0]) {
                let i = ab[0] + x;
                let j = ab[1] + d - x;
                let next = if last {
                    [NONE; 2]
                } else if d + 1 == B {
                    [
                        if i < a {
                            self.work.saved[offset(child_q, i + 1)]
                        } else {
                            NONE
                        },
                        if j < b {
                            self.work.saved[offset(child_q, i)]
                        } else {
                            NONE
                        },
                    ]
                } else {
                    let pos = tri(d + 1) + x;
                    [self.work.live[pos + 1], self.work.live[pos]]
                };
                self.work.live[tri(d) + x] = point(self.offer, [i, j], next, last);
            }
        }
    }
}

#[cfg(test)]
pub fn compare(work: &mut Work, p: &crate::plan::Plan<'_>) -> usize {
    let offer = p.offer();
    assert_eq!(work.open(offer).unwrap().is_some(), p.start().is_some());
    let mut s = Strip {
        offer,
        root: [0; 2],
        lag: offer.prefix(),
        work,
    };
    let [a, b] = offer.shape();
    let mut count = 0;
    for q in (0..a + b).step_by(B) {
        for i in q.saturating_sub(b)..=a.min(q) {
            let j = q - i;
            s.advance([i, j]);
            for x in 0..B.min(a - i + 1) {
                for y in 0..(B - x).min(b - j + 1) {
                    let ab = [i + x, j + y];
                    if ab == [a, b] {
                        continue;
                    }
                    for k in 0..=offer.holds {
                        assert_eq!(s.limits(ab, k), p.limits(ab, k));
                        count += 1;
                    }
                }
            }
        }
    }
    count
}
