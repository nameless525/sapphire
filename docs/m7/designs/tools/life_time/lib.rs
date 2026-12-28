#![forbid(unsafe_code)]
#![no_std]

//! Pure D24 need projections between caller-certified cuts on one world clock.
//! No booking, publication, random draw, gameplay step or time advance happens here.
//! Split at a change to any input except the listed deterministic rates, at external
//! reads or writes, and at any observable deadline. See README.md for the contract.

use core::mem::size_of;

pub const FULL: u16 = 255 * 256;
/// Hunger, energy, hygiene, social, comfort, fun, safety, each 256 * byte + residual.
pub type Needs = [u16; 7];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
    /// Inclusive quiet interval. For a wake at q <= 200, use lo = 201.
    pub lo: u16,
    pub hi: u16,
}

impl Band {
    pub const ALL: Self = Self { lo: 0, hi: FULL };

    fn contains(self, q: u16) -> bool {
        self.lo <= q && q <= self.hi
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub seconds: u64,
    pub rate: [i16; 7],
}

#[derive(Clone, Copy, Debug)]
pub struct Query {
    /// Absolute second at which the first segment began. Can differ per actor.
    pub origin: u64,
    /// Opening state after all whole seconds through this instant.
    pub now: u64,
    pub q: Needs,
    /// Inclusive end, already cut by the owner at the earliest outside barrier.
    pub through: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stop {
    pub at: u64,
    pub q: Needs,
    /// All armed lanes at the first crossing, even at now or through. Zero on
    /// a quiet return. If at == through, any external barrier is still due.
    pub hit: u8,
}

impl Stop {
    /// Only for a normal cold row. Keep the exact at and q for integration.
    /// Fixed appointments, hot and escaped rows retain exact service times.
    pub fn normal_cold_due(self) -> Option<u64> {
        self.at.checked_add((4 - self.at % 4) % 4)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    BadBand,
    EmptyPeriod,
    BadDuration,
    Stale,
    BadClock,
    BadNeed,
    NeedsPlan,
    Incomplete,
}

/// Structural costs for one successful call. A period check reads seven summaries.
/// A visit includes a skipped segment in the search for the opening phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub visits: usize,
    pub checked_period: bool,
    pub skipped_periods: u64,
}

pub struct Pattern<'a> {
    segments: &'a [Segment],
    bands: [Band; 7],
    period: u64,
}

/// Derived data only. The borrow pins the pattern and all its fields.
pub struct Prepared<'a> {
    owner: &'a Pattern<'a>,
    cycle: [Map; 7],
}

// F(x) = clamp(x + d, lo, hi), with lo = F(0), hi = F(FULL).
// The inclusive guard describes exactly the starts with every prefix quiet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Map {
    d: i32,
    lo: u16,
    hi: u16,
    guard: Band,
}

const _: () = assert!(size_of::<[Map; 7]>() == 84);

// Storage checks for the 64-bit targets. These are in-memory views, never wires.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Segment>() == 24);
    assert!(size_of::<Pattern<'_>>() == 56);
    assert!(size_of::<Prepared<'_>>() == 96);
    assert!(size_of::<Query>() == 40);
    assert!(size_of::<Stop>() == 24);
    assert!(size_of::<Work>() == 24);
};

impl Map {
    fn identity(guard: Band) -> Self {
        Self {
            d: 0,
            lo: 0,
            hi: FULL,
            guard,
        }
    }

    fn apply(self, x: u16) -> u16 {
        (i32::from(x) + self.d).clamp(self.lo.into(), self.hi.into()) as u16
    }

    // Pull a following guard back through this monotone map.
    fn preimage(self, next: Band) -> Band {
        const EMPTY: Band = Band { lo: 1, hi: 0 };
        if next.lo > next.hi || self.hi < next.lo || self.lo > next.hi {
            return EMPTY;
        }
        let mut g = self.guard;
        // The overlap check and canonical endpoint values bound both differences.
        if self.lo < next.lo {
            g.lo = g.lo.max((i32::from(next.lo) - self.d) as u16);
        }
        if self.hi > next.hi {
            g.hi = g.hi.min((i32::from(next.hi) - self.d) as u16);
        }
        if g.lo > g.hi {
            EMPTY
        } else {
            g
        }
    }

    fn then(self, next: Self) -> Self {
        let lo = next.apply(self.lo);
        let hi = next.apply(self.hi);
        let d = if lo == hi { 0 } else { self.d + next.d };
        Self {
            d,
            lo,
            hi,
            guard: self.preimage(next.guard),
        }
    }

    fn segment(d: i32, guard: Band) -> Self {
        let lo = d.clamp(0, FULL.into()) as u16;
        let hi = (d + i32::from(FULL)).clamp(0, FULL.into()) as u16;
        let mut f = Self {
            d: if lo == hi { 0 } else { d },
            lo,
            hi,
            guard,
        };
        // A constant-rate segment is monotone in time. Checking both ends suffices.
        f.guard = f.preimage(guard);
        f
    }

    /// First failing period, indexed from zero and capped at count. After one
    /// period we are inside [lo,hi]. Starts then drift monotonically until clamped.
    fn quiet_periods(self, x: u16, count: u64) -> u64 {
        if !self.guard.contains(x) {
            return 0;
        }
        if count <= 1 {
            return count;
        }
        let y = self.apply(x);
        if !self.guard.contains(y) {
            return 1;
        }
        let distance = if self.d > 0 && self.hi > self.guard.hi {
            self.guard.hi - y
        } else if self.d < 0 && self.lo < self.guard.lo {
            y - self.guard.lo
        } else {
            return count;
        };
        count.min(2 + u64::from(u32::from(distance) / self.d.unsigned_abs()))
    }

    fn repeat(self, x: u16, count: u64) -> u16 {
        if count == 0 {
            return x;
        }
        let y = self.apply(x);
        // For a nonzero drift FULL more periods reach a plateau from anywhere.
        let k = (count - 1).min(FULL.into()) as i64;
        (i64::from(y) + k * i64::from(self.d)).clamp(self.lo.into(), self.hi.into()) as u16
    }
}

// Every nonzero integer rate reaches an endpoint in at most FULL seconds.
// Even with the opening q, 32_768 * FULL fits signed i32.
fn elapsed(seconds: u64) -> i32 {
    seconds.min(FULL.into()) as i32
}

impl<'a> Pattern<'a> {
    pub fn new(segments: &'a [Segment], bands: [Band; 7]) -> Result<Self, Error> {
        if bands.iter().any(|g| g.lo > g.hi || g.hi > FULL) {
            return Err(Error::BadBand);
        }
        if segments.is_empty() {
            return Err(Error::EmptyPeriod);
        }
        let mut period = 0_u64;
        for s in segments {
            if s.seconds == 0 {
                return Err(Error::BadDuration);
            }
            period = period.checked_add(s.seconds).ok_or(Error::BadDuration)?;
        }
        Ok(Self {
            segments,
            bands,
            period,
        })
    }

    /// Use the validated, pinned pattern. Rebuild on replacement or restore.
    pub fn prepare(&self) -> Prepared<'_> {
        let mut cycle = [Map::identity(Band::ALL); 7];
        for s in self.segments {
            let dt = elapsed(s.seconds);
            for (i, f) in cycle.iter_mut().enumerate() {
                *f = f.then(Map::segment(i32::from(s.rate[i]) * dt, self.bands[i]));
            }
        }
        Prepared { owner: self, cycle }
    }

    /// Reserve this many segment visits and one period check per projection.
    /// Validation and compilation each visit the input once separately.
    pub fn visit_bound(&self) -> usize {
        2 * self.segments.len()
    }

    fn mask(&self, q: Needs) -> u8 {
        let mut hit = 0;
        for (i, band) in self.bands.iter().enumerate() {
            hit |= u8::from(!band.contains(q[i])) << i;
        }
        hit
    }

    /// Walk at most the rest of one period. The opening has been checked.
    fn walk(&self, out: &mut Stop, mut phase: u64, end: u64, work: &mut Work) {
        for s in self.segments {
            work.visits += 1;
            if phase >= s.seconds {
                phase -= s.seconds;
                continue;
            }
            let dt = (end - out.at).min(s.seconds - phase);
            phase = 0;
            let advance = |n| {
                let t = elapsed(n);
                core::array::from_fn(|i| {
                    (i32::from(out.q[i]) + t * i32::from(s.rate[i])).clamp(0, FULL.into()) as u16
                })
            };
            let q = advance(dt);
            let hit = self.mask(q);
            if hit != 0 {
                let mut first = dt;
                for (i, &r) in s.rate.iter().enumerate() {
                    if hit & (1 << i) != 0 {
                        let band = self.bands[i];
                        let gap = if r > 0 {
                            band.hi - out.q[i]
                        } else {
                            out.q[i] - band.lo
                        };
                        first = first.min(1 + u64::from(gap / r.unsigned_abs()));
                    }
                }
                out.q = advance(first);
                out.hit = self.mask(out.q);
                out.at += first;
                return;
            }
            out.q = q;
            out.at += dt;
            if out.at == end {
                return;
            }
        }
    }

    /// Project a single individual or one exactly homogeneous run. This does
    /// not waive the owner's calendar, reservation or publication obligations.
    pub fn project(&self, plan: &Prepared<'_>, input: Query) -> Result<(Stop, Work), Error> {
        if !core::ptr::eq(self, plan.owner) {
            return Err(Error::Stale);
        }
        self.evaluate(Some(plan), input)
    }

    /// Uncached path for a short window or a single non-repeating schedule.
    /// It never compiles a summary and never walks more than two partial periods.
    pub fn direct(&self, input: Query) -> Result<(Stop, Work), Error> {
        self.evaluate(None, input)
    }

    fn evaluate(&self, plan: Option<&Prepared<'_>>, input: Query) -> Result<(Stop, Work), Error> {
        let Query {
            origin,
            now,
            q,
            through,
        } = input;
        if origin > now || now > through {
            return Err(Error::BadClock);
        }
        if q.iter().any(|&x| x > FULL) {
            return Err(Error::BadNeed);
        }
        if plan.is_none() && through - now > self.period {
            return Err(Error::NeedsPlan);
        }
        let mut out = Stop {
            at: now,
            q,
            hit: self.mask(q),
        };
        let mut work = Work::default();
        if now == through || out.hit != 0 {
            return Ok((out, work));
        }

        let phase = (now - origin) % self.period;
        if phase != 0 {
            self.walk(&mut out, phase, through, &mut work);
            if out.at == through || out.hit != 0 {
                return Ok((out, work));
            }
        }

        if let Some(plan) = plan.filter(|_| through - out.at >= self.period) {
            let periods = (through - out.at) / self.period;
            work.checked_period = true;
            let mut quiet = periods;
            for (i, f) in plan.cycle.iter().enumerate() {
                quiet = f.quiet_periods(out.q[i], quiet);
                if quiet == 0 {
                    break;
                }
            }
            if quiet > 0 {
                for (i, f) in plan.cycle.iter().enumerate() {
                    out.q[i] = f.repeat(out.q[i], quiet);
                }
                out.at += quiet * self.period;
                work.skipped_periods = quiet;
            }
        }
        // Either a partial tail, or the period containing the first crossing.
        if out.at < through {
            self.walk(&mut out, 0, through, &mut work);
        }
        if out.hit == 0 && out.at != through {
            return Err(Error::Incomplete);
        }
        Ok((out, work))
    }
}
