//! Two mutually exclusive directions. A player hold wins ties with launch,
//! drains the throat and may queue behind a hold that has already won.
//! Times in this file are relative 60 Hz ticks. Tickets keep their full width.
use crate::motion::{finish, CLEAR, STEP};

pub type Tick = i32;
pub const N: usize = 64;
pub const K: usize = 2;
pub const HORIZON: Tick = 21_600;
pub const CELLS: usize = (K + 1) * (N + 1) * (N + 1);
const NEVER: Tick = -1;
const ALWAYS: Tick = Tick::MAX;
const SIDES: [usize; 2] = [0, 1];

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Rider {
    pub id: u64,
    pub ticket: u64,
    pub release: Tick,
    pub deadline: Tick, // inclusive latest legal launch
    pub lag: Tick,      // reaction delay behind one's predecessor
}

#[derive(Debug, Clone, Copy)]
pub struct Offer<'a> {
    pub lines: [&'a [Rider]; 2],
    pub holds: usize,
    pub duration: Tick,
}

// B and L are implicit. Every stored finite threshold is bounded by a
// launch deadline. The terminal state has no outgoing branches.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cell(pub(crate) [i16; 2]);
pub const EMPTY: Cell = Cell([-1; 2]);
const _: () = assert!(std::mem::size_of::<Cell>() == 4 && HORIZON <= i16::MAX as Tick);

pub struct Plan<'a> {
    offer: Offer<'a>,
    lag_prefix: [[Tick; N]; 2],
    cells: &'a [Cell],
}

fn earlier(t: Tick, delay: Tick) -> Tick {
    if t == ALWAYS {
        ALWAYS
    } else {
        (t - delay).max(NEVER)
    }
}

fn spacing(p: usize, n: usize, head: Rider) -> Tick {
    if p == n {
        STEP + head.lag
    } else {
        CLEAR
    }
}

fn index(width: usize, height: usize, [a, b]: [usize; 2], k: usize) -> usize {
    (k * height + a) * width + b
}

impl<'a> Offer<'a> {
    pub fn shape(&self) -> [usize; 2] {
        self.lines.map(|line| line.len())
    }

    pub(crate) fn checked_len(&self) -> Result<usize, &'static str> {
        let [a, b] = self.shape();
        if a > N || b > N || self.holds > K || !(1..=HORIZON).contains(&self.duration) {
            return Err("gate bounds");
        }
        let mut ids = [0u64; 2 * N];
        let mut used = 0;
        for line in self.lines {
            let mut prev = 0;
            for r in line {
                if r.id == 0
                    || r.ticket <= prev
                    || !(0..=HORIZON).contains(&r.deadline)
                    || !(0..=r.deadline).contains(&r.release)
                    || !(8..=18).contains(&r.lag)
                {
                    return Err("rider, FIFO or timing");
                }
                ids[used] = r.id;
                used += 1;
                prev = r.ticket;
            }
        }
        ids[..used].sort_unstable();
        if ids[..used].windows(2).any(|w| w[0] == w[1]) {
            return Err("duplicate rider");
        }
        for rider in self.lines[0] {
            if self.lines[1]
                .binary_search_by_key(&rider.ticket, |r| r.ticket)
                .is_ok()
            {
                return Err("duplicate ticket");
            }
        }
        Ok((a + 1) * (b + 1) * (self.holds + 1))
    }

    fn cell(&self, cells: &[Cell], ab: [usize; 2], k: usize) -> Cell {
        let [a, b] = self.shape();
        cells[index(b + 1, a + 1, ab, k)]
    }

    fn empty_bound(&self, cells: &[Cell], ab: [usize; 2], k: usize) -> Tick {
        if ab == self.shape() {
            return ALWAYS;
        }
        let [x, y] = self.cell(cells, ab, k).0;
        Tick::from(x.max(y))
    }

    // Last possible drain before the player's longest interruption.
    fn drain(&self, cells: &[Cell], ab: [usize; 2], k: usize) -> Tick {
        if k == 0 {
            ALWAYS
        } else {
            earlier(self.empty_bound(cells, ab, k - 1), self.duration)
        }
    }

    // Latest start of the last committed actor p. Scan only this cell
    // and its previous hold layer. All earlier actors clear by s_p+CLEAR.
    fn prior(&self, cells: &[Cell], ab: [usize; 2], k: usize, p: usize) -> Tick {
        if ab == self.shape() {
            return ALWAYS;
        }
        if ab[p] == 0 {
            return NEVER;
        }
        let u = self.cell(cells, ab, k).0;
        let mut best = NEVER;
        for n in SIDES {
            if let Some(&head) = self.lines[n].get(ab[n]) {
                best = best.max(earlier(Tick::from(u[n]), spacing(p, n, head)));
            }
        }
        best.min(earlier(self.drain(cells, ab, k), CLEAR))
    }

    // No shared writes, including to scratch, on malformed input or shortage.
    // Infeasibility is a valid table with B = NEVER at the queried cut.
    pub fn compile(self, scratch: &'a mut [Cell]) -> Result<Plan<'a>, &'static str> {
        let count = self.checked_len()?;
        let cells = scratch.get_mut(..count).ok_or("short table")?;
        let [a, b] = self.shape();
        // A launch reads L_A below or L_B on the right. Carry one row
        // and one scalar. Negative L values all lose against any release.
        let mut below = [ALWAYS; N + 1];
        let layer = (a + 1) * (b + 1);
        for k in 0..=self.holds {
            for i in (0..=a).rev() {
                let mut right = ALWAYS;
                let a_head = self.lines[0].get(i);
                for j in (0..=b).rev() {
                    let pos = index(b + 1, a + 1, [i, j], k);
                    if i == a && j == b {
                        below[j] = ALWAYS;
                        cells[pos] = EMPTY;
                        continue;
                    }
                    let drain = if k == 0 {
                        ALWAYS
                    } else {
                        let [x, y] = cells[pos - layer].0;
                        Tick::from(x.max(y)) - self.duration
                    };
                    let bound = |head: Option<&Rider>, next: Tick| {
                        if let Some(r) = head {
                            let u = r.deadline.min(next).min(drain);
                            if r.release <= u {
                                return (u, STEP + r.lag);
                            }
                        }
                        (NEVER, STEP)
                    };
                    let (x, hx) = bound(a_head, below[j]);
                    let (y, hy) = bound(self.lines[1].get(j), right);
                    cells[pos] = Cell([x as i16, y as i16]);
                    below[j] = (x - hx).max(y - CLEAR).min(drain - CLEAR);
                    right = (y - hy).max(x - CLEAR).min(drain - CLEAR);
                }
            }
        }
        Ok(Plan {
            offer: self,
            cells,
            lag_prefix: self.prefix(),
        })
    }

    pub(crate) fn prefix(&self) -> [[Tick; N]; 2] {
        let mut lag_prefix = [[0; N]; 2];
        for n in SIDES {
            for j in 1..self.lines[n].len() {
                lag_prefix[n][j] = lag_prefix[n][j - 1] + self.lines[n][j].lag;
            }
        }
        lag_prefix
    }
}

impl<'a> Plan<'a> {
    pub fn offer(&self) -> Offer<'a> {
        self.offer
    }
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    // For the independent game oracle and author inspection.
    pub fn bounds(&self, ab: [usize; 2], k: usize) -> Option<[Tick; 3]> {
        let [a, b] = self.offer.shape();
        if ab[0] > a || ab[1] > b || k > self.offer.holds {
            return None;
        }
        Some([
            self.offer.empty_bound(self.cells, ab, k),
            self.offer.prior(self.cells, ab, k, 0),
            self.offer.prior(self.cells, ab, k, 1),
        ])
    }

    pub fn start(&'a self) -> Option<Gate<&'a Plan<'a>>> {
        Gate::open(self)
    }
}

pub trait Source {
    fn offer(&self) -> Offer<'_>;
    fn lag(&self, side: usize, j: usize) -> Tick;
    fn limits(&self, ab: [usize; 2], k: usize) -> Cell;
    fn advance(&mut self, _ab: [usize; 2]) {}
    fn viable_through(&self, ab: [usize; 2], k: usize) -> Tick {
        if ab == self.offer().shape() {
            return ALWAYS;
        }
        let [a, b] = self.limits(ab, k).0;
        Tick::from(a.max(b))
    }
}

impl Source for &Plan<'_> {
    fn offer(&self) -> Offer<'_> {
        self.offer
    }
    fn lag(&self, side: usize, j: usize) -> Tick {
        self.lag_prefix[side][j]
    }
    fn limits(&self, ab: [usize; 2], k: usize) -> Cell {
        self.offer.cell(self.cells, ab, k)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Launch {
    pub side: usize,
    pub rank: usize,
    pub id: u64,
    pub ticket: u64,
    pub start: Tick,
    pub finish: Tick,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hold {
    pub request: Tick,
    pub begin: Tick,
    pub end: Tick,
}

pub struct Gate<S> {
    plan: S,
    taken: [usize; 2],
    left: usize,
    ready: Tick, // includes all queued holds
    next_input: Tick,
    last: Option<(usize, Tick)>, // latest launch since the last requested hold
    waves: [[Tick; N]; 2],       // start minus cumulative reaction lag
}

impl<S: Source> Gate<S> {
    pub(crate) fn open(plan: S) -> Option<Self> {
        let left = plan.offer().holds;
        if plan.viable_through([0; 2], left) < 0 {
            return None;
        }
        Some(Self {
            plan,
            taken: [0; 2],
            left,
            ready: 0,
            next_input: 0,
            last: None,
            waves: [[0; N]; 2],
        })
    }

    pub fn offer(&self) -> Offer<'_> {
        self.plan.offer()
    }
    pub fn phases(&self, side: usize) -> &[Tick] {
        &self.waves[side][..self.taken[side]]
    }
    pub fn delay(&self, side: usize, rank: usize) -> Tick {
        self.plan.lag(side, rank)
    }

    pub fn peek(&self) -> Option<Launch> {
        let o = self.offer();
        if self.taken == o.shape() {
            return None;
        }
        let u = self.plan.limits(self.taken, self.left).0;
        let mut winner = None;
        for n in SIDES {
            let rank = self.taken[n];
            let Some(&head) = o.lines[n].get(rank) else {
                continue;
            };
            let mut at = self.ready.max(head.release);
            if let Some((p, s)) = self.last {
                debug_assert!(
                    self.left == 0
                        || s + CLEAR + o.duration
                            <= self.plan.viable_through(self.taken, self.left - 1)
                );
                at = at.max(s + spacing(p, n, head));
            }
            if at <= Tick::from(u[n])
                && winner.is_none_or(|x: Launch| (at, head.ticket) < (x.start, x.ticket))
            {
                winner = Some(Launch {
                    side: n,
                    rank,
                    id: head.id,
                    ticket: head.ticket,
                    start: at,
                    finish: at + finish(o.lines[n].len(), rank),
                });
            }
        }
        assert!(winner.is_some(), "viable state has no successor");
        winner
    }

    // Revalidate a proposed launch after all same-tick requests. Only the
    // immutable prefix can drive movement. A proposal alone emits no steps.
    pub fn commit(&mut self, l: Launch) -> Result<(), &'static str> {
        if self.peek() != Some(l) {
            return Err("stale or incorrect launch");
        }
        self.waves[l.side][l.rank] = l.start - self.delay(l.side, l.rank);
        self.taken[l.side] += 1;
        self.plan.advance(self.taken);
        self.last = Some((l.side, l.start));
        self.next_input = l.start + 1;
        Ok(())
    }

    pub fn request(&mut self, at: Tick, duration: Tick) -> Result<Hold, &'static str> {
        if self.left == 0
            || !(1..=self.offer().duration).contains(&duration)
            || at < self.next_input
            || self.peek().is_none_or(|l| at > l.start)
        {
            return Err("hold outside remaining interval or budget");
        }
        let begin = at
            .max(self.ready)
            .max(self.last.map_or(0, |(_, s)| s + CLEAR));
        let end = begin + duration;
        debug_assert!(end <= self.plan.viable_through(self.taken, self.left - 1));
        self.left -= 1;
        self.last = None;
        self.next_input = at; // another request may be simultaneous
        self.ready = end;
        Ok(Hold {
            request: at,
            begin,
            end,
        })
    }
}
