//! Project only the population occupying the age extension. A high ID can
//! also be resident. An appointment, cancelled ticket or lease is insufficient
//! to decide this class. Require an independently pinned source of ownership.
use crate::age::{Dense, Pair, Plan};
use crate::{Check, COHORT, K, MAX, MESO, MICRO};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub(crate) struct Swap {
    pub incoming: u32,
    pub outgoing: u32,
    pub slot: u32,
}

pub(crate) fn validate_ops(ops: &[Swap]) -> Check<()> {
    demand!(ops.len() <= K, "install cap");
    for (i, o) in ops.iter().enumerate() {
        demand!(
            o.slot > 0 && o.slot <= MICRO as u32 && (i == 0 || ops[i - 1].slot < o.slot),
            "slot order"
        );
        demand!(
            (MESO..u32::MAX).contains(&o.incoming)
                && (MESO..u32::MAX).contains(&o.outgoing)
                && o.incoming != o.outgoing,
            "paired Meso swaps only"
        );
        demand!(
            ops[..i].iter().all(|q| q.incoming != o.incoming
                && q.outgoing != o.outgoing
                && q.incoming != o.outgoing
                && q.outgoing != o.incoming),
            "duplicate identity"
        );
    }
    Ok(())
}

/// Host-side coverage check for the two projected Micro cuts. Distinct legal
/// IDs, generation pins and a complete opening remain WS5 obligations.
pub(crate) fn verify_slots(old: &[u32], new: &[u32], ops: &[Swap], carry: bool) -> Check<()> {
    validate_ops(ops)?;
    demand!(old.len() == MICRO && new.len() == MICRO, "Micro extent");
    demand!(carry || ops.is_empty(), "install on hold");
    let mut expected = ops.iter();
    for (i, (&outgoing, &incoming)) in old.iter().zip(new).enumerate() {
        if outgoing != incoming {
            let actual = Swap {
                incoming,
                outgoing,
                slot: (i + 1) as u32,
            };
            demand!(expected.next() == Some(&actual), "wrong owner");
        }
    }
    demand!(expected.next().is_none(), "missing install");
    Ok(())
}

pub(crate) const CLEAN: u8 = 255;
pub(crate) const HOT: u8 = 0;
pub(crate) const RUN: u8 = 1;
pub(crate) const SINGLE: u8 = 2;
pub(crate) type Mask = [u64; 16];

/// A virtual singleton stands for a separately funded individual in a gap.
/// No raw intervals, including masked parts, may overlap.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Row {
    pub first: u32,
    pub len: u16,
    pub kind: u8,
    pub mask: u8,
}
impl Row {
    pub fn end(self) -> u32 {
        self.first + u32::from(self.len)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Book<'a> {
    pub rows: &'a [Row],
    pub masks: &'a [Mask],
}

/// The interval from the cursor until the next change of coverage.
struct Interval<'a> {
    end: u32,
    active: bool,
    holes: Option<(&'a Mask, u32)>,
}
impl Interval<'_> {
    /// Skip one exact common interval. Count the whole mask only when both
    /// intervals cover it from offset zero through the same validated end.
    fn common(&self, other: &Self, len: u32) -> Option<u32> {
        match (self.holes, other.holes) {
            (None, None) if self.active == other.active => Some(if self.active { len } else { 0 }),
            (Some((a, 0)), Some((b, 0))) if self.end == other.end && a == b => {
                Some(len - a.iter().map(|w| w.count_ones()).sum::<u32>())
            }
            _ => None,
        }
    }

    fn bits(&self, n: u32) -> u64 {
        if !self.active {
            return 0;
        }
        let Some((a, off)) = self.holes else {
            return low(n);
        };
        let i = (off / 64) as usize;
        let b = off % 64;
        let mut w = a[i] >> b;
        if b + n > 64 {
            w |= a[i + 1] << (64 - b);
        }
        !w & low(n)
    }
}

pub(crate) fn low(n: u32) -> u64 {
    if n == 64 {
        u64::MAX
    } else {
        (1u64 << n) - 1
    }
}

impl<'a> Book<'a> {
    pub fn validate(self) -> Check<()> {
        demand!(
            self.rows.len() <= 1024 && self.masks.len() <= 64,
            "directory limits"
        );
        let mut end = 1;
        let mut used = 0u64;
        let mut hot = 0;
        for &r in self.rows {
            let last = u64::from(r.first) + u64::from(r.len);
            demand!(
                r.first >= end
                    && (1..=1024).contains(&r.len)
                    && last <= u64::from(u32::MAX)
                    && r.kind <= SINGLE,
                "raw interval"
            );
            end = r.end();
            if r.first < MESO {
                demand!(end <= MESO && r.kind == HOT, "partition");
            } else {
                demand!(r.first / COHORT == (end - 1) / COHORT, "cohort");
            }
            if r.kind == SINGLE {
                demand!(r.len == 1 && r.mask == CLEAN, "single");
            }
            let mut count = 0usize;
            if r.mask != CLEAN {
                let m = usize::from(r.mask);
                demand!(
                    m < self.masks.len() && (used >> m) & 1 == 0,
                    "mask reference"
                );
                used |= 1u64 << m;
                for (i, &w) in self.masks[m].iter().enumerate() {
                    let n = usize::from(r.len).saturating_sub(64 * i).min(64);
                    demand!(w & !low(n as u32) == 0, "mask padding");
                    count += w.count_ones() as usize;
                }
                demand!(count >= 4 && count < usize::from(r.len), "mask shape");
            }
            if r.kind == HOT {
                hot += usize::from(r.len) - count;
                demand!(hot <= MICRO, "Micro population");
            }
        }
        demand!(
            used.count_ones() as usize == self.masks.len(),
            "orphan mask"
        );
        Ok(())
    }

    fn interval(self, i: &mut usize, pos: u32) -> Interval<'a> {
        while *i < self.rows.len() {
            let r = self.rows[*i];
            if r.kind == HOT || r.end() <= pos {
                *i += 1;
                continue;
            }
            if r.first > pos {
                return Interval {
                    end: r.first,
                    active: false,
                    holes: None,
                };
            }
            let holes =
                (r.mask != CLEAN).then(|| (&self.masks[usize::from(r.mask)], pos - r.first));
            return Interval {
                end: r.end(),
                active: true,
                holes,
            };
        }
        Interval {
            end: u32::MAX,
            active: false,
            holes: None,
        }
    }
}

/// Compare effective membership, never hashes or raw descriptor boundaries.
/// This consumes the *opening* checked install, excluding the deferred FIFO.
pub(crate) fn bind(old: Book<'_>, new: Book<'_>, ops: &[Swap], d: &Dense) -> Check<Plan> {
    d.dimensions()?;
    validate_ops(ops)?;
    old.validate()?;
    new.validate()?;
    let mut pairs = [Pair::default(); K];
    for (pair, op) in pairs.iter_mut().zip(ops) {
        // Missing edits retain impossible ranks and are rejected by Plan::new.
        *pair = Pair {
            slot: op.slot as u16,
            base: d.base[op.slot as usize - 1],
            ext: 0,
            drop: u32::MAX,
            gain: u32::MAX,
        };
    }
    let (mut pos, mut a, mut b) = (MESO, 0, 0);
    let (mut old_rank, mut new_rank) = (0u32, 0u32);
    while pos < u32::MAX {
        let left = old.interval(&mut a, pos);
        let right = new.interval(&mut b, pos);
        let next = left.end.min(right.end);
        demand!(next > pos, "invalid endpoint");
        let len = next - pos;
        if let Some(common) = left.common(&right, len) {
            old_rank += common;
            new_rank += common;
            pos = next;
        } else {
            let n = len.min(64);
            let u = left.bits(n);
            let v = right.bits(n);
            let mut diff = u ^ v;
            while diff != 0 {
                let h = diff.trailing_zeros();
                diff &= diff - 1;
                let id = pos + h;
                if u >> h & 1 != 0 {
                    let idx = ops
                        .iter()
                        .position(|op| op.incoming == id)
                        .ok_or("unknown drop")?;
                    let rank = old_rank + (u & low(h)).count_ones();
                    demand!(rank < MAX as u32, "drop outside");
                    pairs[idx].drop = rank;
                    pairs[idx].ext = d.ext[rank as usize];
                } else {
                    let idx = ops
                        .iter()
                        .position(|op| op.outgoing == id)
                        .ok_or("unknown gain")?;
                    pairs[idx].gain = new_rank + (v & low(h)).count_ones();
                }
            }
            old_rank += u.count_ones();
            new_rank += v.count_ones();
            pos += n;
        }
        demand!(
            old_rank <= MAX as u32 && new_rank <= MAX as u32,
            "population"
        );
    }
    demand!(
        old_rank == new_rank && old_rank as usize == d.population,
        "size differs"
    );
    Plan::new(old_rank as usize, &pairs[..ops.len()])
}
