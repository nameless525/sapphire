//! Offline unit service at dated bells. All IDs zero-based, both endpoints
//! inclusive. See solver.md for the quantifiers and the two certificates.
#![forbid(unsafe_code)]

pub const MAX_BELLS: usize = 1 << 18;
const DIGIT: usize = 1 << 10;
pub const MAX_RESIDENTS: usize = DIGIT * DIGIT;
pub const MAX_OPTIONS: usize = 1 << 21;

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub resident: u32,
    pub first: u32,
    pub last: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub first: u32,
    pub last: u32,
    pub demand: u32,
    pub seats: u64,
}

impl Window {
    /// Signed overload on the original calendar. A negative value means slack.
    pub fn deficit(&self) -> i64 {
        i64::from(self.demand) - self.seats as i64
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    /// Maximum single-window deficit. Break ties by last, then first.
    pub peak: Window,
    /// Minimum total number of extra seats.
    pub minimum: u32,
    /// Seats to add at each bell, with every prefix as cheap as possible.
    pub added: Vec<u32>,
    /// Disjoint original windows whose positive deficits sum to minimum.
    pub packing: Vec<Window>,
    // First safe bell in each suffix, or horizon if none.
    next: Vec<u32>,
}

impl Report {
    /// Earliest safe grant for ONE new ticket after the reported repair.
    /// Each query is independent. Recompute after committing a grant.
    pub fn ticket(&self, first: u32, last: u32) -> Result<Option<u32>> {
        if first > last || last as usize >= self.next.len() {
            return Err("invalid ticket window");
        }
        let b = self.next[first as usize];
        Ok((b <= last).then_some(b))
    }

    pub fn safe_bells(&self) -> impl Iterator<Item = bool> + '_ {
        self.next.iter().enumerate().map(|(b, &t)| b == t as usize)
    }
}

pub(crate) fn buffer<T>(n: usize) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| "allocation failed")?;
    Ok(v)
}

fn zeroed<T: Default + Copy>(n: usize) -> Result<Vec<T>> {
    let mut v = buffer(n)?;
    v.resize(n, T::default());
    Ok(v)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    Histogram,
    Tree,
}

// The forced control in the measurement harness observes the same cap.
const HISTOGRAM_LIMIT: u64 = 1 << 26;

// Stable counting sort by last bell, irrespective of the input order.
#[derive(Clone, Copy, Default)]
pub(crate) struct Event {
    pub(crate) resident: u32,
    pub(crate) first: u32,
}

pub(crate) struct Deadlines {
    offsets: Vec<usize>,
    events: Vec<Event>,
    tracked: usize,
}

// A calendar with a million pass-only names should not initialize a
// million counters. Compact just the mentioned IDs in two stable passes,
// sorting positions so that deadline order stays intact.
fn compact(events: &mut [Event]) -> Result<usize> {
    if events.is_empty() {
        return Ok(0);
    }
    let mut order = buffer(events.len())?;
    order.extend(0..events.len() as u32);
    let mut scratch = zeroed::<u32>(events.len())?;
    for divisor in [1, DIGIT] {
        let digit = |i: u32| events[i as usize].resident as usize / divisor % DIGIT;
        let mut ends = [0_usize; DIGIT];
        for &i in &order {
            ends[digit(i)] += 1;
        }
        for i in 1..DIGIT {
            ends[i] += ends[i - 1];
        }
        for &i in order.iter().rev() {
            let at = &mut ends[digit(i)];
            *at -= 1;
            scratch[*at] = i;
        }
        std::mem::swap(&mut order, &mut scratch);
    }
    let mut previous = u32::MAX;
    let mut count = 0;
    for i in order {
        let id = &mut events[i as usize].resident;
        if *id != previous {
            previous = *id;
            count += 1;
        }
        *id = count - 1;
    }
    Ok(count as usize)
}

impl Deadlines {
    pub(crate) fn new<const REVERSE: bool>(
        bells: usize,
        residents: u32,
        choices: &[Choice],
    ) -> Result<Self> {
        if !(1..=MAX_BELLS).contains(&bells)
            || residents as usize > MAX_RESIDENTS
            || choices.len() > MAX_OPTIONS
        {
            return Err("size limit");
        }
        let mut offsets = zeroed::<usize>(bells + 1)?;
        for c in choices {
            if c.resident >= residents || c.first > c.last || c.last as usize >= bells {
                return Err("invalid choice");
            }
            let end = if REVERSE {
                bells - 1 - c.first as usize
            } else {
                c.last as usize
            };
            offsets[end] += 1;
        }
        for i in 1..=bells {
            offsets[i] += offsets[i - 1];
        }
        let mut events = zeroed(choices.len())?;
        for &Choice {
            resident,
            first,
            last,
        } in choices.iter().rev()
        {
            let (first, last) = if REVERSE {
                (bells as u32 - 1 - last, bells as u32 - 1 - first)
            } else {
                (first, last)
            };
            let at = &mut offsets[last as usize];
            *at -= 1;
            events[*at] = Event { resident, first };
        }
        let tracked = if residents as usize > 4 * choices.len() {
            compact(&mut events)?
        } else {
            residents as usize
        };
        Ok(Self {
            offsets,
            events,
            tracked,
        })
    }

    pub(crate) fn by_deadline(&self) -> impl Iterator<Item = &[Event]> {
        self.offsets
            .windows(2)
            .map(move |p| &self.events[p[0]..p[1]])
    }

    // Compare B(B+1)/2 suffix steps with six steps per tree level per
    // opening or strict advance. Only count advances if the result could
    // go either way. Reuse the same counters in the chosen sweep.
    pub(crate) fn select(&self, forced: Option<Method>) -> Result<(Method, Vec<u32>)> {
        use Method::{Histogram, Tree};
        let n = (self.offsets.len() - 1) as u64;
        let cells = n * (n + 1) / 2;
        if cells > HISTOGRAM_LIMIT && forced == Some(Histogram) {
            return Err("histogram limit");
        }
        let mut latest = zeroed::<u32>(self.tracked)?;
        if let Some(method) = forced {
            return Ok((method, latest));
        }
        let depth = u64::from(n.next_power_of_two().trailing_zeros().max(1));
        let mut need = cells.div_ceil(6 * depth).saturating_sub(n);
        if cells > HISTOGRAM_LIMIT || need > self.events.len() as u64 {
            return Ok((Tree, latest));
        }
        if need > 0 {
            for e in &self.events {
                let after = &mut latest[e.resident as usize];
                if *after <= e.first {
                    *after = e.first + 1;
                    need -= 1;
                    if need == 0 {
                        break;
                    }
                }
            }
            latest.fill(0);
        }
        Ok((if need == 0 { Histogram } else { Tree }, latest))
    }
}

// Each node keeps two maxima and their leftmost positions. The original
// score is demand plus seats before the start. The second also credits
// repairs before the start. Uniform demand increments apply to both.
#[derive(Clone, Copy, Default)]
struct Node {
    original: i64,
    repaired: i64,
    first: u32,
    repair_first: u32,
    uniform: u32,
}

impl Node {
    fn raise(&mut self) {
        self.original += 1;
        self.repaired += 1;
        self.uniform += 1;
    }
}

struct Tree {
    base: usize,
    nodes: Vec<Node>,
}

impl Tree {
    fn new(n: usize) -> Result<Self> {
        let base = n.next_power_of_two();
        Ok(Self {
            base,
            nodes: zeroed(2 * base)?,
        })
    }

    // A partial update never pushes a uniform increment down. It cannot
    // change which child wins, and belongs in exactly one place on a path.
    #[inline]
    fn pull(&mut self, i: usize) {
        let left = self.nodes[2 * i];
        let right = self.nodes[2 * i + 1];
        let a = if left.original >= right.original {
            left
        } else {
            right
        };
        let b = if left.repaired >= right.repaired {
            left
        } else {
            right
        };
        let p = &mut self.nodes[i];
        p.original = a.original + i64::from(p.uniform);
        p.repaired = b.repaired + i64::from(p.uniform);
        p.first = a.first;
        p.repair_first = b.repair_first;
    }

    fn ancestors(&mut self, mut i: usize) {
        while i > 1 {
            i /= 2;
            self.pull(i);
        }
    }

    fn open(&mut self, b: usize, seats_before: i64, added_before: u32) {
        // All earlier ranges ended before b. Future leaves score zero
        // and lose every tie to a nonnegative active leaf to their left.
        let i = self.base + b;
        self.nodes[i] = Node {
            original: seats_before,
            repaired: seats_before + i64::from(added_before),
            first: b as u32,
            repair_first: b as u32,
            uniform: 0,
        };
        self.ancestors(i);
    }

    // Add one on [lo, hi]. Ascend both boundary paths together, taking
    // each wholly interior sibling once, then rebuild the common path.
    fn raise(&mut self, lo: usize, hi: usize) {
        let mut l = self.base + lo;
        let mut r = self.base + hi;
        self.nodes[l].raise();
        if l != r {
            self.nodes[r].raise();
            while l / 2 != r / 2 {
                if l & 1 == 0 {
                    self.nodes[l + 1].raise();
                }
                if r & 1 != 0 {
                    self.nodes[r - 1].raise();
                }
                l /= 2;
                r /= 2;
                self.pull(l);
                self.pull(r);
            }
        }
        self.ancestors(l);
    }
}

#[derive(Clone, Copy, Default)]
struct Step {
    // Minimum extra seats through this prefix.
    cost: u32,
    // Leftmost tight start after repair, or one beyond the current bell.
    tight: u32,
}

fn window(capacity: &[u32], first: u32, last: u32, deficit: i64) -> Window {
    let seats = capacity[first as usize..=last as usize]
        .iter()
        .map(|&n| u64::from(n))
        .sum::<u64>();
    let demand = seats as i64 + deficit;
    debug_assert!((0..=MAX_RESIDENTS as i64).contains(&demand));
    Window {
        first,
        last,
        seats,
        demand: demand as u32,
    }
}

// One backward pass recovers both the disjoint lower bound and the union
// of all tight intervals. The packing may skip an overlapping tight row.
// Such a row still counts against a new ticket.
fn recover(capacity: &[u32], peak: Window, trace: &[Step]) -> Result<Report> {
    let n = capacity.len();
    let minimum = trace[n].cost;
    let mut packing = buffer(n.min(minimum as usize))?;
    let mut added = zeroed(n)?;
    let mut next = zeroed(n)?;
    let mut blocked_from = n as u32;
    let mut available = n as u32;
    let mut cursor = n;
    for b in (0..n).rev() {
        let Step { cost, tight } = trace[b + 1];
        added[b] = cost - trace[b].cost;
        blocked_from = blocked_from.min(tight);
        if blocked_from > b as u32 && (capacity[b] != 0 || added[b] != 0) {
            available = b as u32;
        }
        next[b] = available;

        if cursor == b + 1 {
            if added[b] == 0 {
                cursor = b;
            } else {
                cursor = tight as usize;
                let weight = cost - trace[cursor].cost;
                packing.push(window(capacity, tight, b as u32, i64::from(weight)));
            }
        }
    }
    packing.reverse();
    Ok(Report {
        peak,
        minimum,
        added,
        packing,
        next,
    })
}

struct Scan {
    best: (i64, u32, u32),
    trace: Vec<Step>,
}

impl Scan {
    fn new(n: usize) -> Result<Self> {
        let mut trace = buffer(n + 1)?;
        trace.push(Step::default());
        Ok(Self {
            best: (i64::MIN, 0, 0),
            trace,
        })
    }

    fn record(&mut self, (deficit, first): (i64, u32), step: Step) {
        if deficit > self.best.0 {
            self.best = (deficit, first, self.trace.len() as u32 - 1);
        }
        self.trace.push(step);
    }
}

// Count residents by latest start. In a descending suffix scan the sum of
// counts is precisely D[a,b]. Replace on ties to keep the earliest start.
fn histogram<const REVERSE: bool>(
    cap: &[u32],
    due: &Deadlines,
    latest: &mut [u32],
) -> Result<Scan> {
    let n = cap.len();
    let mut count = zeroed::<u32>(n)?;
    let mut scan = Scan::new(n)?;
    for (b, events) in due.by_deadline().enumerate() {
        for e in events {
            let after = &mut latest[e.resident as usize];
            if *after <= e.first {
                if *after > 0 {
                    count[(*after - 1) as usize] -= 1;
                }
                count[e.first as usize] += 1;
                *after = e.first + 1;
            }
        }
        let mut step = Step {
            cost: scan.trace[b].cost,
            tight: b as u32 + 1,
        };
        let mut row = (i64::MIN, 0);
        let mut score = 0_i64;
        for a in (0..=b).rev() {
            score += i64::from(count[a]) - i64::from(cap[if REVERSE { n - 1 - a } else { a }]);
            if score >= row.0 {
                row = (score, a as u32);
            }
            let required = score + i64::from(scan.trace[a].cost);
            if required >= i64::from(step.cost) {
                step = Step {
                    cost: required as u32,
                    tight: a as u32,
                };
            }
        }
        scan.record(row, step);
    }
    Ok(scan)
}

fn tree_scan<const REVERSE: bool>(
    capacity: &[u32],
    due: &Deadlines,
    latest: &mut [u32],
) -> Result<Scan> {
    let n = capacity.len();
    let mut tree = Tree::new(n)?;
    let mut scan = Scan::new(n)?;
    let mut seats = 0_i64;

    for (b, events) in due.by_deadline().enumerate() {
        let prior = scan.trace[b].cost;
        tree.open(b, seats, prior);
        for e in events {
            // Latest start plus one, with zero denoting no option seen.
            let after = &mut latest[e.resident as usize];
            if *after <= e.first {
                tree.raise(*after as usize, e.first as usize);
                *after = e.first + 1;
            }
        }
        seats += i64::from(capacity[if REVERSE { n - 1 - b } else { b }]);
        let top = tree.nodes[1];
        let deficit = top.original - seats;

        let required = top.repaired - seats;
        // Seats through the horizon < 2^50. A disjoint packing charges
        // each option at most once, so the repair costs at most 2^21.
        let step = if required >= i64::from(prior) {
            debug_assert!(required <= due.events.len() as i64);
            Step {
                cost: required as u32,
                tight: top.repair_first,
            }
        } else {
            Step {
                cost: prior,
                tight: b as u32 + 1,
            }
        };
        scan.record((deficit, top.first), step);
    }
    Ok(scan)
}

fn sweep<const REVERSE: bool>(
    capacity: &[u32],
    residents: u32,
    choices: &[Choice],
    forced: Option<Method>,
) -> Result<(Window, Vec<Step>)> {
    let n = capacity.len();
    let due = Deadlines::new::<REVERSE>(n, residents, choices)?;
    let (method, mut latest) = due.select(forced)?;
    let Scan { best, trace } = match method {
        Method::Histogram => histogram::<REVERSE>(capacity, &due, &mut latest)?,
        Method::Tree => tree_scan::<REVERSE>(capacity, &due, &mut latest)?,
    };
    let (deficit, first, last) = best;
    let peak = if REVERSE {
        window(capacity, n as u32 - 1 - last, n as u32 - 1 - first, deficit)
    } else {
        window(capacity, first, last, deficit)
    };
    Ok((peak, trace))
}

/// Test all independent choices, including passes. Each resident may take
/// at most one listed option. Duplicates and empty lists are permitted.
/// Seat counts are unrestricted u32. For bounds and proof see solver.md.
pub fn analyze(capacity: &[u32], residents: u32, choices: &[Choice]) -> Result<Report> {
    analyze_with(capacity, residents, choices, None)
}

pub(crate) fn analyze_with(
    capacity: &[u32],
    residents: u32,
    choices: &[Choice],
    forced: Option<Method>,
) -> Result<Report> {
    let (peak, trace) = sweep::<false>(capacity, residents, choices, forced)?;
    recover(capacity, peak, &trace)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effect {
    /// Adding k public seats here reduces the remaining minimum by min(k, useful).
    pub useful: u32,
    /// Minimum total extra seats when one NEW ticket is promised here.
    /// Unlike Report::ticket, this allows moving the proposed repairs.
    pub with_ticket: u32,
}

/// Return the standard analysis and the effects of separate one-bell edits.
/// Do not add effects for simultaneous changes. See solver.md for the proof.
pub fn sensitivity(
    capacity: &[u32],
    residents: u32,
    choices: &[Choice],
) -> Result<(Report, Vec<Effect>)> {
    sensitivity_with(capacity, residents, choices, None)
}

pub(crate) fn sensitivity_with(
    capacity: &[u32],
    residents: u32,
    choices: &[Choice],
    forced: Option<Method>,
) -> Result<(Report, Vec<Effect>)> {
    let (peak, forward) = sweep::<false>(capacity, residents, choices, forced)?;
    let (_, reverse) = sweep::<true>(capacity, residents, choices, forced)?;
    let report = recover(capacity, peak, &forward)?;
    let n = capacity.len();
    let mut effects = zeroed(n)?;
    let mut covered_from = n as u32;
    for j in (0..n).rev() {
        let suffix = reverse[n - 1 - j].cost;
        let row = forward[j + 1];
        // Include tight rows that tie with carrying the previous cost.
        // Only rows that extend to a global optimum are relevant here.
        if row.cost + suffix == report.minimum {
            covered_from = covered_from.min(row.tight);
        }
        effects[j] = Effect {
            useful: report.minimum - forward[j].cost - suffix,
            with_ticket: report.minimum + u32::from(covered_from <= j as u32),
        };
    }
    Ok((report, effects))
}
