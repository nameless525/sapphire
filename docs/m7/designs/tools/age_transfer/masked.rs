//! Fast path for shape-preserving changes to already-masked nonresident runs.
//! The unique writer borrows the exact validated rows and masks for the whole
//! lifetime of its directory. A matching sequence number alone is insufficient.
use crate::age::{Dense, Pair, Plan};
use crate::roster::{low, validate_ops, Book, Mask, Row, Swap, CLEAN, HOT, RUN};
use crate::{Check, K, MAX, MESO};
use std::mem::size_of;

#[repr(C, align(64))]
#[derive(Eq, PartialEq)]
pub(crate) struct Prefix {
    group: [u32; 16],
    local: [u16; 1024],
}
impl Prefix {
    pub const fn empty() -> Self {
        Self {
            group: [0; 16],
            local: [0; 1024],
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Change {
    index: u16,
    offset: u16,
    mask: u8,
    delta: i8,
}
#[derive(Default)]
#[repr(C)]
pub(crate) struct Patch {
    events: [Change; 2 * K],
    count: u8,
    reserved: [u8; 7],
}
const _: () = assert!(size_of::<Patch>() == 128);

/// The 64-byte header includes all three borrows. Allocate the aligned
/// prefix storage before play. Neither is an engine wire record.
#[repr(C, align(64))]
pub(crate) struct Masked<'a> {
    frontier: u64,
    population: u32,
    rows: &'a [Row],
    masks: &'a mut [Mask],
    prefix: &'a mut Prefix,
}
pub(crate) const INDEX: usize = size_of::<Masked>() + size_of::<Prefix>();
const _: () = assert!(INDEX == 2176);

/// All indices are particular to one exclusive writer. Consuming the edit
/// prevents reuse. Drop an uninstalled edit to leave the opening unchanged.
#[must_use]
pub(crate) struct Edit<'w, 'a> {
    owner: &'w mut Masked<'a>,
    plan: Plan,
    patch: Patch,
}
pub(crate) struct Installed<'w, 'a>(Edit<'w, 'a>);

fn count(mask: &Mask) -> u32 {
    mask.iter().map(|w| w.count_ones()).sum()
}

impl<'a> Masked<'a> {
    pub fn new(
        rows: &'a [Row],
        masks: &'a mut [Mask],
        frontier: u64,
        prefix: &'a mut Prefix,
    ) -> Check<Self> {
        demand!(frontier > 0, "frontier");
        Book { rows, masks }.validate()?;
        let mut n = 0;
        prefix.group.fill(0);
        prefix.local.fill(0);
        for (i, r) in rows.iter().enumerate() {
            if i % 64 == 0 {
                prefix.group[i / 64] = n;
            }
            // At most 63 preceding rows of at most 1,024 people.
            prefix.local[i] = (n - prefix.group[i / 64]) as u16;
            if r.kind != HOT {
                let holes = if r.mask == CLEAN {
                    0
                } else {
                    count(&masks[usize::from(r.mask)])
                };
                n += u32::from(r.len) - holes;
            }
        }
        demand!(n <= MAX as u32, "population");
        Ok(Self {
            frontier,
            population: n,
            rows,
            masks,
            prefix,
        })
    }

    pub fn frontier(&self) -> u64 {
        self.frontier
    }
    pub fn masks(&self) -> &[Mask] {
        self.masks
    }
    #[cfg(test)]
    pub fn same_prefix(&self, other: &Self) -> bool {
        self.prefix == other.prefix && self.population == other.population
    }

    fn seek(&self, id: u32, gain: bool) -> Check<(u32, Change)> {
        demand!((MESO..u32::MAX).contains(&id), "not Meso");
        let e = self.rows.partition_point(|r| r.first <= id);
        demand!(e > 0, "before row zero");
        let i = e - 1;
        let row = self.rows[i];
        demand!(
            id < row.end() && row.kind == RUN && row.mask != CLEAN,
            "requires structural plan"
        );
        let off = (id - row.first) as usize;
        let mask = &self.masks[usize::from(row.mask)];
        let word = off / 64;
        let bit = off % 64;
        demand!(((mask[word] >> bit) & 1 != 0) == gain, "old owner");
        let holes = mask[..word].iter().map(|w| w.count_ones()).sum::<u32>()
            + (mask[word] & low(bit as u32)).count_ones();
        let prefix = &self.prefix;
        let rank = prefix.group[i / 64] + u32::from(prefix.local[i]) + off as u32 - holes;
        Ok((
            rank,
            Change {
                index: i as u16,
                offset: off as u16,
                mask: row.mask,
                delta: if gain { 1 } else { -1 },
            },
        ))
    }

    /// The writer determines both sides. A caller cannot substitute another
    /// opening with the same count or attach arbitrary replacement rows.
    pub fn prepare(&mut self, frontier: u64, ops: &[Swap], d: &Dense) -> Check<Edit<'_, 'a>> {
        demand!(
            frontier == self.frontier() && frontier <= u64::MAX - 2,
            "stale or exhausted frontier"
        );
        validate_ops(ops)?;
        demand!(!ops.is_empty(), "empty patch");
        d.dimensions()?;
        demand!(d.population == self.population as usize, "stale population");
        let mut pairs = [Pair::default(); K];
        let mut patch = Patch {
            count: (2 * ops.len()) as u8,
            ..Patch::default()
        };
        for (i, o) in ops.iter().enumerate() {
            let (drop, u) = self.seek(o.incoming, false)?;
            let (before, v) = self.seek(o.outgoing, true)?;
            let add = ops.iter().filter(|op| op.outgoing < o.outgoing).count() as u32;
            let del = ops.iter().filter(|op| op.incoming < o.outgoing).count() as u32;
            let gain = (before + add).checked_sub(del).ok_or("invalid prefix")?;
            pairs[i] = Pair {
                slot: o.slot as u16,
                base: d.base[o.slot as usize - 1],
                ext: d.ext[drop as usize],
                drop,
                gain,
            };
            patch.events[i] = u;
            patch.events[i + ops.len()] = v;
        }
        // Attach the total rank change to just one event per run. Distinct
        // bit flips always execute, but a balanced run needs no prefix writes.
        let mut net = [0i8; 64];
        let events = &mut patch.events[..usize::from(patch.count)];
        for e in events.iter() {
            net[usize::from(e.mask)] += e.delta;
        }
        for e in events {
            let m = usize::from(e.mask);
            e.delta = std::mem::take(&mut net[m]);
            if e.delta == 0 {
                continue;
            }
            let holes = count(&self.masks[m]) as i32 - i32::from(e.delta);
            demand!(
                holes >= 4 && holes < i32::from(self.rows[usize::from(e.index)].len),
                "requires structural plan"
            );
        }
        let plan = Plan::new(self.population as usize, &pairs[..ops.len()])?;
        Ok(Edit {
            owner: self,
            plan,
            patch,
        })
    }

    fn shift(&mut self, e: Change) {
        let i = usize::from(e.index);
        let off = usize::from(e.offset);
        self.masks[usize::from(e.mask)][off / 64] ^= 1u64 << (off % 64);
        if e.delta == 0 {
            return;
        }
        let g = i / 64;
        let end = self.rows.len().min((g + 1) * 64);
        let groups = self.rows.len().div_ceil(64);
        let local = &mut self.prefix.local[i + 1..end];
        let upper = &mut self.prefix.group[g + 1..groups];
        // Each contributor has either its old or its new legal population,
        // even midway through the patch. Each later prefix changes once.
        let amount = e.delta.unsigned_abs();
        if e.delta > 0 {
            for x in local {
                *x += u16::from(amount);
            }
            for x in upper {
                *x += u32::from(amount);
            }
        } else {
            for x in local {
                *x -= u16::from(amount);
            }
            for x in upper {
                *x -= u32::from(amount);
            }
        }
    }
}

impl<'w, 'a> Edit<'w, 'a> {
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Only once all other owners, including the ages, have preflighted.
    pub fn install(self) -> Installed<'w, 'a> {
        for &e in &self.patch.events[..usize::from(self.patch.count)] {
            self.owner.shift(e);
        }
        self.owner.frontier += 1;
        Installed(self)
    }
}

impl Installed<'_, '_> {
    pub fn owner(&self) -> &Masked<'_> {
        self.0.owner
    }
    pub fn undo(self) {
        let edit = self.0;
        for &e in edit.patch.events[..usize::from(edit.patch.count)]
            .iter()
            .rev()
        {
            edit.owner.shift(Change {
                delta: -e.delta,
                ..e
            });
        }
        edit.owner.frontier += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn group_carry() {
        let ids = (MESO..MESO + MAX as u32).collect::<Vec<_>>();
        let rows = crate::fixture::runrows(&ids, 1024, RUN);
        let mut prefix = crate::masked::Prefix::empty();
        let m = Masked::new(&rows, &mut [], 1, &mut prefix).unwrap();
        let p = &m.prefix;
        assert_eq!((p.local[63], p.local[64], p.group[1]), (64512, 0, 65536));
    }
}
