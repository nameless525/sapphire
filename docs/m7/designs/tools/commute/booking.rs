//! Fresh, explicitly ordered offer. Ordinals are private arithmetic. Only
//! durable IDs identify a person at the booking, age and career boundaries.
use crate::index::{Census, COHORT, JOBS, MESO, SEED};
use world::cognition_social::{admit_flow, split_ticketed_run, CohortFlowRun24, FlowCut};
use world::polities_society_camp::{eval_cold_bio_chain, ColdLifeDelta8, LifeBucket, LIFE_JOB};

pub const A: u32 = MESO + 0xcc5;
pub const B: u32 = A + 1;
pub const C: u32 = MESO + 3 * COHORT;
pub const D: u32 = C + 1;
pub const CREW: [u32; 4] = [A, B, C, D];
pub const SWITCH: usize = 18; // Before the first issue on day 7.
pub const QUAY: usize = 7;
pub const RIDGE: usize = 30;
pub const RANK: usize = 58; // A is 59th in full ticket order, not a new ID.
const PARTS: usize = 7; // Four cohorts, at most two *adjacent* named places.

#[derive(Eq, PartialEq, Clone, Copy, Debug, Default)]
pub struct Positions {
    pub installed: Option<age_transfer::Exchange>,
    pub jobs: Option<[ColdLifeDelta8; 2]>,
}
impl Positions {
    pub(crate) fn peer(&self, id: u32) -> u32 {
        if self.installed.is_some() {
            match id {
                A => B,
                B => A,
                _ => id,
            }
        } else {
            id
        }
    }
    pub fn locate(&self, index: &Census, cid: u32) -> Option<(usize, usize)> {
        index.position(self.peer(cid))
    }
    pub fn who(&self, index: &Census, job: usize, rank: usize) -> Option<u32> {
        Some(self.peer(index.resolve(job, rank)?))
    }

    pub(crate) fn matches(&self, changed: bool) -> bool {
        if !changed {
            return *self == Self::default();
        }
        let Some(map) = self.installed else {
            return false;
        };
        let expected = [
            ColdLifeDelta8::new(A, LIFE_JOB, 7, RIDGE as u16).unwrap(),
            ColdLifeDelta8::new(B, LIFE_JOB, 7, QUAY as u16).unwrap(),
        ];
        map.before == [C, D]
            && map.after == [A, B]
            && map.drop == [3269, 3270]
            && map.gain == [74998, 74999]
            && self.jobs == Some(expected)
    }

    // Both people are present, willing and independently authorized in this
    // closed scenario. No letter, notice or wheel event can sign a contract.
    fn proposed(index: &Census, cursor: u64) -> Result<Self, &'static str> {
        let mut rows = [(0, 0, 0, 0); 4];
        let a = index.position(A).ok_or("missing picker")?;
        let b = index.position(B).ok_or("missing carrier")?;
        let jobs = [
            ColdLifeDelta8::new(A, LIFE_JOB, 7, b.0 as u16).map_err(|_| "picker")?,
            ColdLifeDelta8::new(B, LIFE_JOB, 7, a.0 as u16).map_err(|_| "carrier")?,
        ];
        let pages = LifeBucket::checked(A >> 15, &jobs).map_err(|_| "biography")?;
        for (i, cid) in CREW.into_iter().enumerate() {
            let (job, rank) = index.position(cid).ok_or("role")?;
            let page = if cid >> 15 == A >> 15 {
                pages
            } else {
                LifeBucket::confirmed_absent(cid >> 15).map_err(|_| "other page")?
            };
            let read =
                |day| eval_cold_bio_chain(SEED, cid, day, Some(page)).map_err(|_| "unproved job");
            let old = read(6)?;
            let new = read(7)?;
            if !old.alive
                || !new.alive
                || old.job as usize != job
                || old.kin != new.kin
                || old.home != new.home
            {
                return Err("changed biography");
            }
            rows[i] = (cid, job, rank, new.job as usize);
        }
        let proof = age_transfer::career(7, cursor, rows)?;
        if proof.before != [C, D]
            || proof.after != [A, B]
            || proof.drop != [3269, 3270]
            || proof.gain != [74_998, 74_999]
        {
            return Err("different S0 installation");
        }
        let next = Self {
            installed: Some(proof),
            jobs: Some(jobs),
        };
        // An adjacent integer swap keeps both ID lists ordered. A generic
        // transfer needs a new incidence proof (and possibly new splits).
        for (cid, _, _, job) in rows {
            let (j, r) = next.locate(index, cid).ok_or("new position")?;
            if j != job
                || next.who(index, j, r) != Some(cid)
                || (r > 0 && next.who(index, j, r - 1).is_none_or(|x| x >= cid))
                || (r + 1 < index.total(j) && next.who(index, j, r + 1).is_none_or(|x| x <= cid))
            {
                return Err("not in ascending ID order");
            }
        }
        Ok(next)
    }
}

// Stable individual histories travel with their owners. A shared count is
// legal only because EVERY member has the same answer on every occurrence.
#[derive(Default, Clone, Copy, Eq, PartialEq, Debug)]
pub struct Piece {
    pub lo: u16,
    pub end: u16,
    pub rides: u16,
}

#[derive(Default, Clone, Copy, Eq, PartialEq, Debug)]
pub struct Layout {
    pieces: [Piece; PARTS],
    used: u16,
    pub count: u16,
}
impl Layout {
    pub fn parts(&self) -> &[Piece] {
        &self.pieces[..usize::from(self.used)]
    }
    fn push(&mut self, lo: usize, end: usize) -> Result<(), &'static str> {
        if lo != usize::from(self.count)
            || lo >= end
            || end > DOWN_MASK as usize
            || self.used as usize == PARTS
        {
            return Err("rank fragment");
        }
        self.pieces[usize::from(self.used)] = Piece {
            lo: lo as u16,
            end: end as u16,
            rides: 0,
        };
        self.used += 1;
        self.count = end as u16;
        Ok(())
    }

    // Invoke W4 on a one-based local ordinal interval. No synthetic ordinal
    // escapes this arithmetic call or reaches a persistence/identity API.
    pub fn build(index: &Census, j: usize, ticket: u64, at: u64) -> Result<Self, &'static str> {
        let fixed: &[usize] = match j {
            QUAY => &[RANK, RANK + 1],
            RIDGE => &[51],
            27 => &[1189],
            37 => &[1168],
            _ => &[],
        };
        let mut result = Self::default();
        for cohort in 0..4 {
            let start = usize::from(result.count);
            let count = index.count(cohort, j);
            if !(1..=1024).contains(&count) {
                return Err("unsupported posting");
            }
            let end = start + count;
            let base = ticket.checked_add(start as u64).ok_or("cursor")?;
            base.checked_add(count as u64).ok_or("cursor")?;
            let named = fixed.iter().copied().filter(|&r| start <= r && r < end);
            let mut points = [0; 2];
            let mut n = 0;
            for x in named {
                points[n] = (x - start + 1) as u32;
                n += 1;
            }
            if n == 0 {
                result.push(start, end)?;
                continue;
            }
            let range = CohortFlowRun24 {
                first_id: 1,
                len: count as u32,
                next_due_sec: at,
                exc_mask_idx: u16::MAX,
                rate_profile: j as u16,
                flags: 0,
            };
            let parts = split_ticketed_run(range, base, &points[..n]).map_err(|_| "W4 split")?;
            let mut hole = 0;
            for (r, low) in parts.into_iter().flatten() {
                let begin = start + (r.first_id - 1) as usize;
                if low != ticket + begin as u64 {
                    return Err("lost ticket offset");
                }
                while hole < n && points[hole] < r.first_id {
                    let x = start + points[hole] as usize - 1;
                    result.push(x, x + 1)?;
                    hole += 1;
                }
                result.push(begin, begin + r.len as usize)?;
            }
            while hole < n {
                let x = start + points[hole] as usize - 1;
                result.push(x, x + 1)?;
                hole += 1;
            }
        }
        Ok(result)
    }

    pub fn same_places(&self, other: &Self) -> bool {
        self.count == other.count
            && self.used == other.used
            && self
                .parts()
                .iter()
                .zip(other.parts())
                .all(|(a, b)| (a.lo, a.end) == (b.lo, b.end))
    }
    pub fn charge(&self) -> u32 {
        1 + u32::from(self.used)
    } // One seat pool.
    pub fn piece(&self, rank: usize) -> Option<usize> {
        self.parts()
            .iter()
            .position(|p| usize::from(p.lo) <= rank && rank < usize::from(p.end))
    }
    pub fn rides(&self, rank: usize) -> Option<u16> {
        Some(self.parts()[self.piece(rank)?].rides)
    }
    fn person(&mut self, rank: usize) -> Result<&mut u16, &'static str> {
        let i = self.piece(rank).ok_or("no interval")?;
        let p = &mut self.pieces[i];
        if p.lo + 1 != p.end {
            return Err("needs a permanent boundary");
        }
        Ok(&mut p.rides)
    }
    pub fn receive(&mut self, grant: Grant) -> Result<(), &'static str> {
        let mut after = *self;
        for p in &mut after.pieces[..self.used as usize] {
            let first = usize::from(p.lo);
            if grant.crosses(p.lo, p.end) {
                return Err("new unpriced divergence");
            }
            if grant.admits(first) {
                p.rides = p.rides.checked_add(1).ok_or("career exhausted")?;
            }
        }
        *self = after;
        Ok(())
    }
}

pub fn exchange(
    index: &Census,
    current: &Positions,
    career: &mut [Layout; JOBS],
    cursor: u64,
) -> Result<Positions, &'static str> {
    if *current != Positions::default() {
        return Err("duplicate exchange");
    }
    let proposed = Positions::proposed(index, cursor)?;
    let mut first = career[QUAY];
    let mut second = career[RIDGE];
    std::mem::swap(first.person(RANK)?, second.person(51)?);
    career[QUAY] = first;
    career[RIDGE] = second;
    Ok(proposed)
}

const WITHDRAW: u16 = 1 << 15;
const DOWN_MASK: u16 = 0x0fff;
// A single, globally fixed withdrawal at zero-based rank 58 is possible
// only on one dated visit. Every other place through the cutoff boards.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Grant(u16);
impl Grant {
    pub fn plain(n: usize) -> Option<Self> {
        (n <= DOWN_MASK as usize).then_some(Self(n as u16))
    }

    pub fn new(layout: &Layout, capacity: usize, withdraw: bool) -> Result<Self, &'static str> {
        if withdraw && layout.count as usize <= RANK {
            return Err("withdrawal outside list");
        }
        let stop = usize::min(layout.count as usize, capacity);
        let skip = withdraw && stop > RANK && stop < layout.count as usize;
        let end = (stop + usize::from(skip)) as u16;
        let grant = Self(end | if withdraw { WITHDRAW } else { 0 });
        if layout.parts().iter().any(|p| grant.crosses(p.lo, p.end)) {
            return Err("new unpriced divergence");
        }
        Ok(grant)
    }
    pub fn withdrawn(&self) -> bool {
        self.0 & WITHDRAW != 0
    }
    pub fn admits(&self, rank: usize) -> bool {
        rank < usize::from(self.0 & DOWN_MASK) && !(self.withdrawn() && rank == RANK)
    }
    pub fn seats(&self) -> u32 {
        let end = self.0 & DOWN_MASK;
        u32::from(end) - u32::from(self.withdrawn() && usize::from(end) > RANK)
    }
    fn crosses(&self, lo: u16, end: u16) -> bool {
        let inside = |v| lo < v && v < end;
        inside(self.0 & DOWN_MASK)
            || (self.withdrawn() && (inside(RANK as u16) || inside(RANK as u16 + 1)))
    }
    pub fn packed(&self) -> u16 {
        self.0
    }
}

// The other two charges are set by an explicit fixture, not production
// dispatch prices. This never authorizes a schedule or grants a WU credit.
pub fn fits(operators: u32, dispatches: u32, recorded: u32) -> bool {
    let expense = FlowCut {
        at_u: 65_536,
        cost: [dispatches, operators, recorded],
    };
    admit_flow(65_536, [0; 3], [48, 64, 64], &[expense]) == Ok(65_536)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hole_ticket_carry_and_irreversible_fragment() {
        let index = Census::build();
        let head = (1u64 << 32) - RANK as u64;
        let l = Layout::build(&index, QUAY, head, 5).unwrap();
        assert_eq!(l.charge(), 8);
        assert!(Layout::build(&index, QUAY, u64::MAX - index.total(QUAY) as u64 + 1, 5).is_err());
        for k in 0..=l.count as usize + 1 {
            for w in [false, true] {
                let mut remaining = k;
                let expected = (0..usize::from(l.count))
                    .map(|r| {
                        let got = remaining > 0 && !(w && r == RANK);
                        remaining -= usize::from(got);
                        got
                    })
                    .collect::<Vec<_>>();
                let compatible = l.parts().iter().all(|p| {
                    let part = &expected[p.lo as usize..p.end as usize];
                    part.iter().all(|&yes| yes == part[0])
                });
                match Grant::new(&l, k, w) {
                    Ok(grant) => {
                        assert!(compatible);
                        assert_eq!(grant.seats() as usize, k - remaining);
                        for (r, &got) in expected.iter().enumerate() {
                            assert_eq!(grant.admits(r), got);
                        }
                    }
                    Err(_) => assert!(!compatible),
                }
            }
        }
    }

    #[test]
    fn no_partial_exchange_or_late_count_overflow() {
        let index = Census::compact();
        let mut layout = std::array::from_fn(|j| Layout::build(&index, j, 1, 0).unwrap());
        *layout[QUAY].person(RANK).unwrap() = 7;
        *layout[RIDGE].person(51).unwrap() = 3;
        let open = layout;
        let old = Positions::default();
        assert!(exchange(&index, &old, &mut layout, 1_800_002).is_err());
        assert_eq!(layout, open);
        let roles = exchange(&index, &old, &mut layout, 1_800_001).unwrap();
        assert!(roles.matches(true));
        assert_eq!(layout[QUAY].rides(RANK), Some(3));
        assert_eq!(layout[RIDGE].rides(51), Some(7));
        let once = layout;
        assert!(exchange(&index, &roles, &mut layout, 1_800_001).is_err());
        assert_eq!(layout, once);

        let mut all = layout[QUAY];
        let full = Grant::new(&all, all.count as usize, false).unwrap();
        let tail = all.used as usize - 1;
        all.pieces[tail].rides = u16::MAX;
        let before = all;
        assert!(all.receive(full).is_err());
        assert_eq!(all, before);
    }

    #[test]
    fn exact_cap_and_one_more() {
        let index = Census::build();
        let charge = 16
            + (0..JOBS)
                .step_by(8)
                .map(|j| Layout::build(&index, j, 1, 0).unwrap().charge())
                .sum::<u32>();
        assert_eq!(charge, 56);
        // Four separate interior exclusions cost an extra fragment and
        // the departure itself, one each. One further notice cannot fit.
        let mut extra = 0;
        for j in [0, 8, 16, 24] {
            let r = CohortFlowRun24 {
                first_id: 1,
                len: index.count(0, j) as u32,
                next_due_sec: 60,
                exc_mask_idx: u16::MAX,
                rate_profile: j as u16,
                flags: 0,
            };
            let kept = split_ticketed_run(r, 1, &[2])
                .unwrap()
                .into_iter()
                .flatten()
                .count();
            extra += kept as u32 - 1 + 1;
        }
        assert_eq!(extra, 8);
        assert!(fits(charge + extra, 48, 64));
        assert!(!fits(charge + extra + 1, 48, 64));
        assert!(!fits(charge, 49, 64));
        assert!(!fits(charge, 48, 65));
    }
}
