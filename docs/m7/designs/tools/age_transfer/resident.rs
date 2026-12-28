//! MobileHigh100k's 16-bit CompactReverseMap v1. The live path stages
//! sparse writes and their exact inverse under one owner borrow. R = C.
//! The independent allocating rebuild exists only in the host oracle.
use crate::roster::{validate_ops, Swap};
use crate::{Check, MICRO};

const M: usize = 30_208;
const PER_PASS: usize = 64;
const _: () = assert!(M <= u16::MAX as usize && MICRO < 1 << 15);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Map {
    buckets: Vec<u16>,
    pub search: u64,
}

fn location(id: u32) -> Check<(usize, u16)> {
    demand!((1..u32::MAX).contains(&id), "resident ID");
    let x = id.wrapping_mul(0x9e37_79b9);
    let h = x ^ (x >> 16);
    Ok((
        ((u64::from(h) * M as u64) >> 32) as usize,
        ((h & 1) << 15) as u16,
    ))
}

impl Map {
    /// Sort by home and ID. A first linear sweep gives the carry into zero
    /// on a ring. A second sweep from that carry fixes all final positions.
    pub fn rebuild(owners: &[u32]) -> Check<Self> {
        demand!(owners.len() == MICRO, "resident extent");
        let mut sorted = Vec::with_capacity(MICRO);
        for (index, &id) in owners.iter().enumerate() {
            if id != 0 {
                let (home, tag) = location(id)?;
                sorted.push((home, id, tag | (index + 1) as u16));
            }
        }
        sorted.sort_unstable();
        demand!(
            sorted.windows(2).all(|p| p[0].1 != p[1].1),
            "duplicate resident"
        );
        let mut next = sorted
            .iter()
            .fold(0, |at, row| at.max(row.0) + 1)
            .saturating_sub(M);
        let mut buckets = vec![0; M];
        let mut search = 0;
        for (home, _, code) in sorted {
            next = next.max(home);
            demand!(buckets[next % M] == 0, "bulk overlap");
            buckets[next % M] = code;
            search += (next - home + 1) as u64;
            next += 1;
        }
        Ok(Self { buckets, search })
    }

    /// Assumes independently validated disjoint coverage of residents and
    /// nonresidents. Both directions are priced before exposing any edit.
    pub fn prepare<'a>(
        &'a mut self,
        owners: &'a mut [u32],
        ops: &'a [Swap],
        work: &mut Work,
        restore_cap: u64,
    ) -> Check<Edit<'a>> {
        validate_ops(ops)?;
        // The host may supply tighter limits. Cap each attempt even if
        // malformed occupancy would otherwise never reach an empty bucket.
        demand!(work.limits.iter().all(|r| r[PROBE] <= 512), "map probe cap");
        demand!(
            owners.len() == MICRO && self.search <= restore_cap,
            "opening"
        );
        for op in ops {
            demand!(owners[op.slot as usize - 1] == op.outgoing, "occupant");
        }
        let mut edit = Edit {
            search: [self.search, 0],
            map: self,
            owners,
            ops,
            writes: [Write::default(); 2 * PER_PASS],
            count: 0,
            steps: [0; 4],
        };
        for pass in 0..2 {
            let mut stage = Stage {
                edit: &mut edit,
                work,
                pass,
                new_owners: pass == 1,
            };
            let mut search = stage.edit.search[pass];
            for index in 0..ops.len() {
                let op = stage.op(index);
                let before = stage.probes();
                stage.erase(op)?;
                search = search
                    .checked_sub(stage.probes() - before - 1)
                    .ok_or("search underflow")?;
            }
            stage.edit.steps[2 * pass] = stage.edit.count;
            stage.new_owners = !stage.new_owners;
            for i in 0..ops.len() {
                let op = stage.op(i);
                let before = stage.probes();
                stage.insert(op)?;
                search = search
                    .checked_add(stage.probes() - before)
                    .ok_or("search overflow")?;
            }
            stage.edit.steps[2 * pass + 1] = stage.edit.count;
            if pass == 0 {
                demand!(search <= restore_cap, "restore liability");
                stage.edit.search[1] = search;
            } else {
                demand!(search == stage.edit.search[0], "inverse liability");
            }
        }
        for w in &edit.writes[..edit.count] {
            let i = usize::from(w.bucket);
            demand!(edit.value(i) == edit.map.buckets[i], "inverse bucket");
        }
        Ok(edit)
    }
}

const PROBE: usize = 0;
const READ: usize = 1;
const MOVE: usize = 2;
const WRITE: usize = 3;

#[derive(Debug)]
pub(super) struct Work {
    pub limits: [[u64; 4]; 2],
    pub used: [[u64; 4]; 2],
}
impl Default for Work {
    fn default() -> Self {
        Self {
            limits: [[512, 512, 64, 64]; 2],
            used: [[0; 4]; 2],
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Write {
    bucket: u16,
    code: u16,
}

/// Staged erase/insert, then inverse erase/insert. All writes are private
/// until both directions succeed. Only the current edge can be reversed.
#[must_use]
pub(super) struct Edit<'a> {
    map: &'a mut Map,
    owners: &'a mut [u32],
    ops: &'a [Swap],
    writes: [Write; 2 * PER_PASS],
    count: usize,
    steps: [usize; 4],
    search: [u64; 2],
}
pub(super) struct Installed<'a>(Edit<'a>);

impl<'a> Edit<'a> {
    fn value(&self, bucket: usize) -> u16 {
        self.writes[..self.count]
            .iter()
            .rev()
            .find(|w| usize::from(w.bucket) == bucket)
            .map_or_else(|| self.map.buckets[bucket], |w| w.code)
    }
    fn apply(&mut self, pass: usize) {
        let [erase, insert, inverse_erase, inverse_insert] = self.steps;
        let (a, b, c) = if pass == 0 {
            (0, erase, insert)
        } else {
            (insert, inverse_erase, inverse_insert)
        };
        for w in &self.writes[a..b] {
            self.map.buckets[usize::from(w.bucket)] = w.code;
        }
        // Model the owner transition under the fence. Controls and generation
        // pins are checked and exchanged by the enclosing WS5 owner.
        for op in self.ops {
            self.owners[op.slot as usize - 1] = if pass == 0 { op.incoming } else { op.outgoing };
        }
        for w in &self.writes[b..c] {
            self.map.buckets[usize::from(w.bucket)] = w.code;
        }
        self.map.search = self.search[1 - pass];
    }
    pub fn install(mut self) -> Installed<'a> {
        self.apply(0);
        Installed(self)
    }
}
impl Installed<'_> {
    pub fn view(&self) -> (&Map, &[u32]) {
        (self.0.map, self.0.owners)
    }
    pub fn undo(mut self) {
        self.0.apply(1);
    }
}

struct Stage<'w, 'a> {
    edit: &'w mut Edit<'a>,
    work: &'w mut Work,
    pass: usize,
    new_owners: bool,
}

impl Stage<'_, '_> {
    fn op(&self, i: usize) -> Swap {
        let ops = self.edit.ops;
        if self.pass == 0 {
            return ops[i];
        }
        let o = ops[ops.len() - 1 - i];
        Swap {
            incoming: o.outgoing,
            outgoing: o.incoming,
            slot: o.slot,
        }
    }
    fn probes(&self) -> u64 {
        self.work.used[self.pass][PROBE]
    }
    fn debit(&mut self, kind: usize) -> Check<()> {
        let used = &mut self.work.used[self.pass][kind];
        demand!(*used < self.work.limits[self.pass][kind], "map budget");
        *used += 1;
        Ok(())
    }
    fn probe(&mut self, i: usize) -> Check<u16> {
        self.debit(PROBE)?;
        Ok(self.edit.value(i))
    }
    fn row(&mut self, slot: u32) -> Check<u32> {
        self.debit(READ)?;
        demand!((1..=MICRO as u32).contains(&slot), "map slot");
        if self.new_owners {
            if let Some(op) = self.edit.ops.iter().find(|op| op.slot == slot) {
                return Ok(op.incoming);
            }
        }
        Ok(self.edit.owners[slot as usize - 1])
    }
    fn binding(&mut self, code: u16) -> Check<(u32, usize)> {
        let id = self.row(u32::from(code & 0x7fff))?;
        let (home, tag) = location(id)?;
        demand!(tag == code & 0x8000, "map fingerprint");
        Ok((id, home))
    }
    fn write(&mut self, i: usize, code: u16) -> Check<()> {
        let base = if self.pass == 0 {
            0
        } else {
            self.edit.steps[1]
        };
        demand!(self.edit.count - base < PER_PASS, "private map staging");
        self.debit(WRITE)?;
        self.edit.writes[self.edit.count] = Write {
            bucket: i as u16,
            code,
        };
        self.edit.count += 1;
        Ok(())
    }
    fn erase(&mut self, op: Swap) -> Check<()> {
        let (mut hole, tag) = location(op.outgoing)?;
        loop {
            let word = self.probe(hole)?;
            demand!(word != 0, "missing resident");
            if word & 0x8000 == tag && self.binding(word)?.0 == op.outgoing {
                demand!(u32::from(word & 0x7fff) == op.slot, "wrong resident slot");
                break;
            }
            hole = (hole + 1) % M;
        }
        loop {
            let i = (hole + 1) % M;
            let code = self.probe(i)?;
            if code == 0 || self.binding(code)?.1 == i {
                break;
            }
            self.debit(MOVE)?;
            self.write(hole, code)?;
            hole = i;
        }
        self.write(hole, 0)
    }
    fn insert(&mut self, op: Swap) -> Check<()> {
        let mut id = self.row(op.slot)?;
        demand!(id == op.incoming, "wrong install");
        let (mut home, tag) = location(id)?;
        let mut code = tag | op.slot as u16;
        let mut i = home;
        loop {
            let word = self.probe(i)?;
            if word == 0 {
                return self.write(i, code);
            }
            let (old, at) = self.binding(word)?;
            demand!(old != id, "duplicate insert");
            if (i + M - home) % M > (i + M - at) % M || home == at && id < old {
                self.debit(MOVE)?;
                self.write(i, code)?;
                (id, home, code) = (old, at, word);
            }
            i = (i + 1) % M;
        }
    }
}

impl Map {
    pub fn append(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.search.to_le_bytes());
        for &word in &self.buckets {
            out.extend_from_slice(&word.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::sample;
    use crate::{K, MESO};

    #[test]
    fn replay_against_independent_bulk_positions() {
        let mut seed = 44;
        for trial in 0..96 {
            let n = MICRO - trial * 241;
            let mut owners = vec![0; MICRO];
            for (i, id) in owners[..n].iter_mut().enumerate() {
                *id = MESO + i as u32 * 3;
            }
            let old = owners.clone();
            let mut target = owners.clone();
            let mut slots = sample(n, trial % K + 1, &mut seed);
            slots.sort_unstable();
            let ops = slots
                .iter()
                .map(|&i| {
                    target[i] += 1;
                    Swap {
                        incoming: target[i],
                        outgoing: old[i],
                        slot: i as u32 + 1,
                    }
                })
                .collect::<Vec<_>>();
            let mut map = Map::rebuild(&owners).unwrap();
            let fresh = Map::rebuild(&target).unwrap();
            let opening = map.clone();
            let mut work = Work::default();
            let staged = map
                .prepare(&mut owners, &ops, &mut work, 1_000_000)
                .unwrap();
            let installed = staged.install();
            assert_eq!(installed.view(), (&fresh, target.as_slice()));
            installed.undo();
            assert!(map == opening && owners == old);
            for field in [PROBE, MOVE, WRITE] {
                assert_eq!(work.used[0][field], work.used[1][field]);
            }
            assert!(work.used[1][READ] <= work.used[1][PROBE]);
        }
    }

    #[test]
    fn wrapped_tie_and_private_capacity() {
        let tied = (MESO..u32::MAX)
            .filter(|&id| location(id).unwrap().0 == M - 1)
            .take(PER_PASS + 2)
            .collect::<Vec<_>>();
        let mut owners = vec![0; MICRO];
        owners[..4].copy_from_slice(&tied[1..5]);
        let ops = [Swap {
            incoming: tied[0],
            outgoing: tied[1],
            slot: 1,
        }];
        let mut map = Map::rebuild(&owners).unwrap();
        let original = map.clone();
        let mut cost = Work::default();
        let installed = map
            .prepare(&mut owners, &ops, &mut cost, 10)
            .unwrap()
            .install();
        let (now, ids) = installed.view();
        assert_eq!(*now, Map::rebuild(ids).unwrap());
        installed.undo();
        assert_eq!(map, original);
        assert_eq!(cost.used[0][MOVE], 6);
        for code in [0, original.buckets[M - 1] ^ 0x8000, u16::MAX] {
            map.buckets[M - 1] = code;
            let corrupted = map.clone();
            assert!(map
                .prepare(&mut owners, &ops, &mut Work::default(), 10)
                .is_err());
            assert_eq!(map, corrupted);
        }
        owners[..PER_PASS + 1].copy_from_slice(&tied[1..]);
        let mut map = Map::rebuild(&owners).unwrap();
        let opening = map.clone();
        let mut cost = Work::default();
        assert_eq!(
            map.prepare(&mut owners, &ops, &mut cost, 10_000).err(),
            Some("private map staging")
        );
        assert_eq!(cost.used[0][WRITE], PER_PASS as u64);
        assert_eq!(map, opening);
        owners[0] = owners[1];
        assert!(Map::rebuild(&owners).is_err());
        owners[0] = u32::MAX;
        assert!(Map::rebuild(&owners).is_err());
    }
}
