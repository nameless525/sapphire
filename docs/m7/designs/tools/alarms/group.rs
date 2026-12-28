use crate::life_time::{self as life, Band, Needs, Pattern, Prepared, Query, Segment, Stop, FULL};
use core::ops::Range;

pub const LIMIT: usize = 1024;
const ALL: u8 = 0x7f;

#[cfg(target_pointer_width = "64")]
const _: () = {
    use core::mem::size_of;
    assert!(size_of::<Recipe<'_>>() == 128);
    assert!(size_of::<Plan<'_>>() == 104);
    assert!(size_of::<Work>() == 32);
    assert!(size_of::<Event>() == 48);
    assert!(size_of::<Group<'_>>() == 96);
    assert!(size_of::<Map>() == 42);
};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Error {
    Life(life::Error),
    Empty,
    OverLimit,
    BadRange,
    UnsharedOpening,
    WorkOverflow,
    StaleRevision,
    RevisionExhausted,
    SplitRequired,
}

impl From<life::Error> for Error {
    fn from(e: life::Error) -> Self {
        Self::Life(e)
    }
}

/// Additional work after binding the members and recipe. A build or validation
/// reads one complete period. Visits include the search for a partial opening.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub struct Work {
    pub visits: usize,
    pub drift_visits: usize,
    pub projections: u16,
    pub checks: u16,
    pub builds: u16,
    pub validations: u16,
    pub residual_rows: u16,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Event {
    pub at: u64,
    /// Union of actual alarm bits. Resolve actor ties with Group::ties.
    pub hit: u8,
    /// In shared mode, lanes losing their common residual at this second.
    pub split: u8,
    pub work: Work,
}

pub struct Recipe<'a> {
    normal: Pattern<'a>,
    segments: &'a [Segment],
    pub(crate) bands: [Band; 7],
    period: u64,
    drift: Needs,
    byte_rates: u8,
}

/// Prepared once for repeated private forecasts using the same recipe.
pub struct Plan<'a> {
    recipe: &'a Recipe<'a>,
    prepared: Prepared<'a>,
}

// Only d modulo 65536 is needed. A positive output width proves that the
// first point on the surviving slope is in [0, FULL], so the residue of that
// *point* identifies it uniquely. Never cap elapsed time for this calculation.
fn add_drift(d: &mut Needs, rate: [i16; 7], seconds: u64) {
    for (v, r) in d.iter_mut().zip(rate) {
        *v = v.wrapping_add((r as u16).wrapping_mul(seconds as u16));
    }
}

impl<'a> Recipe<'a> {
    pub fn new(segments: &'a [Segment], bands: [Band; 7]) -> Result<Self, Error> {
        let normal = Pattern::new(segments, bands)?;
        let mut period = 0;
        let mut drift = [0; 7];
        let mut byte_rates = ALL;
        for s in segments {
            period += s.seconds; // sum checked by Pattern
            add_drift(&mut drift, s.rate, s.seconds);
            for (i, &r) in s.rate.iter().enumerate() {
                if r % 256 != 0 {
                    byte_rates &= !(1 << i);
                }
            }
        }
        Ok(Self {
            normal,
            segments,
            bands,
            period,
            drift,
            byte_rates,
        })
    }

    pub fn prepare(&self) -> Plan<'_> {
        Plan {
            recipe: self,
            prepared: self.normal.prepare(),
        }
    }

    fn translation(&self, phase: u64, dt: u64, work: &mut Work) -> Result<Needs, Error> {
        let cycles = (dt / self.period) as u16;
        let mut d = self.drift.map(|v| v.wrapping_mul(cycles));
        let rem = dt % self.period;
        if rem > 0 {
            // The tail occupies [phase,end) plus [0,wrap), even for a
            // period of u64::MAX. Its segment contributions may be summed
            // in either order. The endpoints themselves always use life_time.
            let first = rem.min(self.period - phase);
            let end = phase + first;
            let wrap = rem - first;
            work.drift_visits = work
                .drift_visits
                .checked_add(self.segments.len())
                .ok_or(Error::WorkOverflow)?;
            let mut start = 0;
            for s in self.segments {
                let stop = start + s.seconds;
                let suffix = stop.min(end).saturating_sub(start.max(phase));
                let prefix = stop.min(wrap).saturating_sub(start);
                add_drift(&mut d, s.rate, prefix + suffix);
                start = stop;
            }
        }
        Ok(d)
    }
}

pub(crate) fn mask(q: Needs, bands: &[Band; 7]) -> u8 {
    let mut m = 0;
    for (i, g) in bands.iter().enumerate() {
        m |= u8::from(q[i] < g.lo || q[i] > g.hi) << i;
    }
    m
}

/// Immutable view of the individual opening values at a shared current cut.
/// lo/hi are exact coordinatewise extrema, possibly from different members.
/// The pivot is the opening value at the lower end of the surviving slope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Group<'a> {
    rows: &'a [Needs],
    at: u64,
    lo: Needs,
    hi: Needs,
    pivot: Needs,
    bands: [Band; 7],
    hit: u8,
    // Bit set iff certified. A clear bit can mean unknown after a private jump.
    shared: u8,
}

impl<'a> Group<'a> {
    /// One full pass. The caller binds slice order to the authoritative IDs.
    pub fn new(now: u64, members: &'a [Needs]) -> Result<Self, Error> {
        if members.is_empty() {
            return Err(Error::Empty);
        }
        if members.len() > LIMIT {
            return Err(Error::OverLimit);
        }
        let mut lo = members[0];
        let mut hi = lo;
        let mut shared = ALL;
        for q in members {
            for i in 0..7 {
                if q[i] > FULL {
                    return Err(life::Error::BadNeed.into());
                }
                if q[i] as u8 != lo[i] as u8 {
                    shared &= !(1 << i);
                }
                lo[i] = lo[i].min(q[i]);
                hi[i] = hi[i].max(q[i]);
            }
        }
        Ok(Self {
            rows: members,
            at: now,
            lo,
            hi,
            pivot: lo,
            bands: [Band::ALL; 7],
            hit: 0,
            shared,
        })
    }

    pub fn at(&self) -> u64 {
        self.at
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn map(&self) -> Map {
        Map {
            lo: self.lo,
            hi: self.hi,
            pivot: self.pivot,
        }
    }

    pub(crate) fn certified(&self) -> bool {
        self.shared == ALL
    }

    pub fn needs(&self, i: usize) -> Option<Needs> {
        Some(self.map().apply(*self.rows.get(i)?))
    }

    pub fn stop(&self, i: usize) -> Option<Stop> {
        let q = self.needs(i)?;
        Some(Stop {
            at: self.at,
            q,
            hit: mask(q, &self.bands),
        })
    }

    /// Mask at the latest returned instant, zero before the first projection.
    pub fn hit(&self, i: usize) -> Option<u8> {
        self.stop(i).map(|s| s.hit)
    }

    /// Ordered by slice rank. The owner retains durable ID and tie ordering.
    pub fn ties(&self) -> impl Iterator<Item = (usize, u8)> + '_ {
        let n = if self.hit == 0 { 0 } else { self.len() };
        (0..n).filter_map(|i| {
            let hit = self.hit(i)?;
            (hit != 0).then_some((i, hit))
        })
    }

    /// Rebuild on a nonempty contiguous slice, including after clipping.
    /// Partitioning raw IDs, tickets and ownership remains external.
    pub fn subset(&self, range: Range<usize>) -> Result<Self, Error> {
        let rows = self.rows.get(range).ok_or(Error::BadRange)?;
        let mut out = *self;
        out.rows = rows;
        let mut lo = out.needs(0).ok_or(Error::Empty)?;
        let mut hi = lo;
        out.shared = ALL;
        for j in 1..rows.len() {
            let q = out.needs(j).ok_or(Error::BadRange)?;
            for i in 0..7 {
                if q[i] as u8 != lo[i] as u8 {
                    out.shared &= !(1 << i);
                }
                lo[i] = lo[i].min(q[i]);
                hi[i] = hi[i].max(q[i]);
            }
        }
        for i in 0..7 {
            out.pivot[i] = if hi[i] == lo[i] {
                0
            } else {
                self.pivot[i] + (lo[i] - self.lo[i])
            };
        }
        out.lo = lo;
        out.hi = hi;
        out.hit = mask(lo, &out.bands) | mask(hi, &out.bands);
        Ok(out)
    }

    fn residuals(&self, work: &mut Work) -> Option<[u8; 7]> {
        let r = self.lo.map(|q| q as u8);
        if self.shared != ALL {
            if self.hi.map(|q| q as u8) != r {
                return None;
            }
            // Equal endpoints can hide interior divergence after two clips.
            for i in 0..self.len() {
                work.residual_rows += 1;
                if self.needs(i)?.map(|q| q as u8) != r {
                    return None;
                }
            }
        }
        Some(r)
    }

    /// Exact at this cut only. A private jump can require a full scan.
    pub fn common_residuals(&self) -> Option<[u8; 7]> {
        self.residuals(&mut Work::default())
    }

    /// First alarm or inclusive outside cut. For individually reconstructible
    /// bars only. This mode can pass a divergence in the low bytes.
    pub fn project(
        &self,
        recipe: &Recipe<'_>,
        origin: u64,
        through: u64,
    ) -> Result<(Self, Event), Error> {
        self.evaluate(recipe, None, origin, through, false)
    }

    pub fn project_prepared(
        &self,
        plan: &Plan<'_>,
        origin: u64,
        through: u64,
    ) -> Result<(Self, Event), Error> {
        self.evaluate(plan.recipe, Some(&plan.prepared), origin, through, false)
    }

    /// Also cut at the first loss of shared residuals. A split returns a
    /// private prediction. Reserve the split or exact exceptions before use.
    pub fn project_shared(
        &self,
        recipe: &Recipe<'_>,
        origin: u64,
        through: u64,
    ) -> Result<(Self, Event), Error> {
        self.evaluate(recipe, None, origin, through, true)
    }

    fn evaluate(
        &self,
        recipe: &Recipe<'_>,
        plan: Option<&Prepared<'_>>,
        origin: u64,
        through: u64,
        shared: bool,
    ) -> Result<(Self, Event), Error> {
        if origin > self.at || through < self.at {
            return Err(life::Error::BadClock.into());
        }
        let mut work = Work::default();
        let mut g = *self;
        g.bands = recipe.bands;
        g.hit = mask(g.lo, &g.bands) | mask(g.hi, &g.bands);
        if shared {
            g.residuals(&mut work).ok_or(Error::UnsharedOpening)?;
            g.shared = ALL;
        }
        let mut split = 0;
        while g.hit == 0 && g.at < through {
            // Byte-aligned openings stay aligned under whole-byte rates and
            // both rails. A constant lane cannot separate again.
            let watching = |i: usize| {
                g.lo[i] != g.hi[i] && (recipe.byte_rates & (1 << i) == 0 || g.lo[i] % 256 != 0)
            };
            let (lo, hi) = if shared && (0..7).any(watching) {
                g.watch_width(recipe, origin, through, &mut work)?
            } else {
                let cache = if plan.is_none() && through - g.at > recipe.period {
                    work.builds += 1;
                    Some(recipe.normal.prepare())
                } else {
                    None
                };
                let probe = Probe {
                    pattern: &recipe.normal,
                    plan: plan.or(cache.as_ref()),
                };
                g.endpoints(probe, probe, origin, through, &mut work)?
            };
            let phase = (g.at - origin) % recipe.period;
            let d = if lo.q != hi.q {
                recipe.translation(phase, lo.at - g.at, &mut work)?
            } else {
                [0; 7]
            };
            for i in 0..7 {
                let width = hi.q[i] - lo.q[i];
                if width == 0 {
                    g.pivot[i] = 0;
                    g.shared |= 1 << i;
                } else {
                    g.pivot[i] = g.pivot[i]
                        .wrapping_add(lo.q[i])
                        .wrapping_sub(g.lo[i])
                        .wrapping_sub(d[i]);
                    debug_assert!(g.pivot[i] <= FULL - width);
                    if shared && width % 256 != 0 {
                        split |= 1 << i;
                        g.shared &= !(1 << i);
                    } else if !shared && width < g.hi[i] - g.lo[i] {
                        g.shared &= !(1 << i);
                    }
                }
            }
            g.at = lo.at;
            g.lo = lo.q;
            g.hi = hi.q;
            g.hit = mask(g.lo, &g.bands) | mask(g.hi, &g.bands);
            if split != 0 {
                break;
            }
            // Only a whole-byte width loss can cause a quiet early return
            // from the probes. There can be at most 7 * 255 such losses.
        }
        Ok((
            g,
            Event {
                at: g.at,
                hit: g.hit,
                split,
                work,
            },
        ))
    }

    fn watch_width(
        &self,
        recipe: &Recipe<'_>,
        origin: u64,
        through: u64,
        work: &mut Work,
    ) -> Result<(Stop, Stop), Error> {
        let mut low = recipe.bands;
        let mut high = low;
        for i in 0..7 {
            if recipe.byte_rates & (1 << i) != 0 && self.lo[i] % 256 == 0 {
                continue;
            }
            let width = self.hi[i] - self.lo[i];
            low[i].hi = low[i].hi.min(FULL - width);
            high[i].lo = high[i].lo.max(width);
        }
        // Opening was quiet. Each tightened band still contains its endpoint.
        let a = Pattern::new(recipe.segments, low)?;
        let b = Pattern::new(recipe.segments, high)?;
        work.validations += 2;
        let long = through - self.at > recipe.period;
        let pa = long.then(|| a.prepare());
        let pb = long.then(|| b.prepare());
        if long {
            work.builds += 2;
        }
        self.endpoints(
            Probe {
                pattern: &a,
                plan: pa.as_ref(),
            },
            Probe {
                pattern: &b,
                plan: pb.as_ref(),
            },
            origin,
            through,
            work,
        )
    }

    fn endpoints(
        &self,
        a: Probe<'_>,
        b: Probe<'_>,
        origin: u64,
        through: u64,
        work: &mut Work,
    ) -> Result<(Stop, Stop), Error> {
        let mut q = Query {
            origin,
            now: self.at,
            through,
            q: self.lo,
        };
        let mut low = a.run(q, work)?;
        if self.lo == self.hi {
            return Ok((low, low));
        }
        q.through = low.at;
        let high = b.run(Query { q: self.hi, ..q }, work)?;
        if high.at < low.at {
            q.through = high.at;
            low = a.run(q, work)?;
        }
        debug_assert_eq!(low.at, high.at);
        Ok((low, high))
    }
}

#[derive(Copy, Clone)]
struct Probe<'a> {
    pattern: &'a Pattern<'a>,
    plan: Option<&'a Prepared<'a>>,
}

impl Probe<'_> {
    fn run(self, q: Query, work: &mut Work) -> Result<Stop, Error> {
        let (result, stats) = match self.plan {
            Some(plan) => self.pattern.project(plan, q)?,
            None => self.pattern.direct(q)?,
        };
        work.projections += 1;
        work.visits = work
            .visits
            .checked_add(stats.visits)
            .ok_or(Error::WorkOverflow)?;
        work.checks += u16::from(stats.checked_period);
        Ok(result)
    }
}

/// One common transform restricted to the live opening extrema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Map {
    pub lo: Needs,
    pub hi: Needs,
    pub pivot: Needs,
}

impl Map {
    pub fn apply(&self, x: Needs) -> Needs {
        core::array::from_fn(|j| {
            self.lo[j]
                + x[j]
                    .saturating_sub(self.pivot[j])
                    .min(self.hi[j] - self.lo[j])
        })
    }

    /// Restrict the parent to this child and compose the pending transforms.
    /// If the slope survives it begins only after both lower plateaus.
    pub fn then(&self, parent: Self) -> Self {
        let lo = parent.apply(self.lo);
        let hi = parent.apply(self.hi);
        let pivot = core::array::from_fn(|j| {
            if lo[j] == hi[j] {
                0
            } else {
                self.pivot[j] + parent.pivot[j].saturating_sub(self.lo[j])
            }
        });
        Self { lo, hi, pivot }
    }
}
