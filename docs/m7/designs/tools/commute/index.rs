//! Fresh founding only. Keys are (cohort, founding occupation, occurrence ordinal).
//! The public identity space, ages, existing bookings and previous cuts are untouched.
use std::{cell::Cell, mem::size_of};
use world::polities_society_camp::{eval_cold_bio_chain, LifeBucket};

pub const JOBS: usize = 64;
pub const SEED: u64 = 7;
pub const REMOTE: usize = 75_000;
pub const N: usize = 100_000;
pub const MESO: u32 = 1 << 31;
pub const COHORT: u32 = 1 << 15;
pub const LENGTH: [usize; 4] = [32_768, 32_768, 9_464, 25_000];
pub const LABEL_BASE: [usize; 4] = [0, 512, 1024, 1172];
pub const PAGE_BASE: [usize; 5] = [0, 16, 32, 37, 50];

pub fn id(t: usize, l: usize) -> u32 {
    assert!(t < 4 && l < LENGTH[t]);
    MESO + t as u32 * COHORT + l as u32
}

pub fn decode(cid: u32) -> Option<(usize, usize)> {
    let rank = cid.checked_sub(MESO)?;
    let t = (rank / COHORT) as usize;
    let l = (rank % COHORT) as usize;
    (t < 4 && l < LENGTH[t]).then_some((t, l))
}
pub fn founder_job(cid: u32) -> usize {
    let page = LifeBucket::confirmed_absent(cid >> 15).unwrap();
    eval_cold_bio_chain(SEED, cid, 0, Some(page)).unwrap().job as usize
}

type Columns = [[u64; 6]; 1563];
type Prefix = [[u16; 64]; 50];

/// Host-only counters include the regenerated labels, or six-word
/// equality blocks and label reads. They do not bill a live operator.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Reads {
    pub calls: u64,
    pub labels: u64,
    pub words: u64,
    pub probes: u64,
    pub hits: u64,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
struct Mark {
    id: u32,
    job: u16,
    rank: u16,
}
type Pins = [Mark; 12];
const _: () = assert!(size_of::<Pins>() == 96);

pub struct Census {
    /// Four promised ID slots and both of their order witnesses.
    pins: Option<Box<Pins>>,
    planes: Option<Box<Columns>>,
    sums: Prefix,
    work: Cell<Reads>,
}
const _: () = assert!(size_of::<Columns>() == 75_024 && size_of::<Prefix>() == 6_400);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Locator {
    pub cohort: usize,
    pub job: usize,
    pub rank: usize,
}
impl Census {
    pub fn meter(&self) -> Reads {
        self.work.get()
    }
    pub(crate) fn bill(&self, labels: usize, blocks: usize) {
        let mut r = self.work.get();
        r.calls += 1;
        r.labels += labels as u64;
        r.words += 6 * blocks as u64;
        self.work.set(r);
    }
    pub fn build() -> Self {
        Self::cook(true, None, |_, _| {})
    }
    pub fn compact() -> Self {
        Self::cook(false, None, |_, _| {})
    }
    pub(crate) fn cook(
        materialize: bool,
        requested: Option<[(usize, usize); 4]>,
        mut visit: impl FnMut(u32, usize),
    ) -> Self {
        let mut ranks = [0usize; JOBS];
        let mut r = Self {
            pins: requested.map(|_| Box::new([Mark::default(); 12])),
            planes: materialize.then(|| Box::new([[0; 6]; 1563])),
            sums: [[0; 64]; 50],
            work: Cell::default(),
        };
        for t in 0..4 {
            let mut counts = [0; 64];
            for i in 0..LENGTH[t] {
                let cid = id(t, i);
                let j = founder_job(cid);
                visit(cid, j);
                if let (Some(fixed), Some(ref mut pins)) = (requested, &mut r.pins) {
                    for (n, (job, k)) in fixed.into_iter().enumerate() {
                        if job == j && k.abs_diff(ranks[j]) <= 1 {
                            let a = 3 * n + (ranks[j] + 1 - k);
                            pins[a] = Mark {
                                id: cid,
                                job: j as u16,
                                rank: ranks[j].try_into().unwrap(),
                            };
                        }
                    }
                    ranks[j] += 1;
                }
                counts[j] += 1;
                if let Some(p) = &mut r.planes {
                    for bit in 0..6 {
                        p[LABEL_BASE[t] + i / 64][bit] |= (((j >> bit) & 1) as u64) << (i % 64);
                    }
                }
                if i % 2048 == 2047 || i + 1 == LENGTH[t] {
                    r.sums[PAGE_BASE[t] + i / 2048] = counts;
                }
            }
        }
        r
    }
    pub fn count(&self, t: usize, j: usize) -> usize {
        self.sums[PAGE_BASE[t + 1] - 1][j] as usize
    }
    pub fn total(&self, j: usize) -> usize {
        (0..4).map(|t| self.count(t, j)).sum()
    }
    pub fn job(&self, cid: u32) -> Option<usize> {
        let (t, l) = decode(cid)?;
        let mut out = 0;
        for (i, &w) in self.planes.as_ref()?[LABEL_BASE[t] + l / 64]
            .iter()
            .enumerate()
        {
            out |= (((w >> (l % 64)) & 1) as usize) << i;
        }
        Some(out)
    }
    fn members(&self, t: usize, j: usize, word: usize) -> u64 {
        let mut result = u64::MAX;
        for (bit, &mask) in self.planes.as_ref().unwrap()[LABEL_BASE[t] + word]
            .iter()
            .enumerate()
        {
            result &= if j >> bit & 1 == 1 { mask } else { !mask };
        }
        let n = (LENGTH[t] - 64 * word).min(64);
        result & (u64::MAX >> (64 - n))
    }
    fn rank(&self, cid: u32, j: usize, stored: bool) -> Option<usize> {
        let (t, l) = decode(cid)?;
        if j >= JOBS {
            return None;
        }
        let block = l / 2048;
        let mut r = if block == 0 {
            0
        } else {
            self.sums[PAGE_BASE[t] + block - 1][j] as usize
        };
        if stored {
            for word in block * 32..l / 64 {
                r += self.members(t, j, word).count_ones() as usize;
            }
            let mask = self.members(t, j, l / 64) & ((1u64 << (l % 64)) - 1);
            r += mask.count_ones() as usize;
        } else {
            for i in block * 2048..l {
                r += usize::from(founder_job(id(t, i)) == j);
            }
        }
        Some(r)
    }
    pub fn locate(&self, cid: u32, stored: bool) -> Option<Locator> {
        let (t, l) = decode(cid)?;
        let stored = stored && self.planes.is_some();
        if stored {
            self.bill(0, 2 + l % 2048 / 64);
        } else {
            self.bill(1 + l % 2048, 0);
        }
        let j = if stored {
            self.job(cid)?
        } else {
            founder_job(cid)
        };
        Some(Locator {
            cohort: t,
            job: j,
            rank: self.rank(cid, j, stored)?,
        })
    }
    pub fn select(&self, loc: Locator, stored: bool) -> Option<u32> {
        let Locator {
            cohort: t,
            job: j,
            rank: r,
        } = loc;
        if t >= 4 || j >= JOBS || r >= self.count(t, j) {
            return None;
        }
        let slices = &self.sums[PAGE_BASE[t]..PAGE_BASE[t + 1]];
        let b = slices.partition_point(|lane| lane[j] as usize <= r);
        let mut left = r - if b == 0 { 0 } else { slices[b - 1][j] as usize };
        if stored && self.planes.is_some() {
            for w in b * 32..((b + 1) * 32).min(LENGTH[t].div_ceil(64)) {
                let mut m = self.members(t, j, w);
                let cnt = m.count_ones() as usize;
                if left < cnt {
                    for _ in 0..left {
                        m &= m - 1;
                    }
                    self.bill(0, w - b * 32 + 1);
                    return Some(id(t, w * 64 + m.trailing_zeros() as usize));
                }
                left -= cnt;
            }
        } else {
            for i in b * 2048..((b + 1) * 2048).min(LENGTH[t]) {
                let cid = id(t, i);
                if founder_job(cid) == j {
                    if left == 0 {
                        self.bill(i - b * 2048 + 1, 0);
                        return Some(cid);
                    }
                    left -= 1;
                }
            }
        }
        None
    }
    fn probe(&self, find: impl Fn(&Mark) -> bool) -> Option<Mark> {
        let pins = self.pins.as_ref()?;
        let mut work = self.work.get();
        for &p in pins.iter() {
            work.probes += 1;
            if find(&p) {
                work.calls += 1;
                work.hits += 1;
                self.work.set(work);
                return Some(p);
            }
        }
        self.work.set(work);
        None
    }
    pub(crate) fn before(&self, cohort: usize, block: usize) -> [u16; JOBS] {
        if block == 0 {
            [0; JOBS]
        } else {
            self.sums[PAGE_BASE[cohort] + block - 1]
        }
    }
    pub(crate) fn pinned(&self, cid: u32) -> Option<(usize, usize)> {
        self.probe(|m| m.id == cid)
            .map(|p| (usize::from(p.job), usize::from(p.rank)))
    }
    pub fn position(&self, cid: u32) -> Option<(usize, usize)> {
        if let Some(place) = self.pinned(cid) {
            return Some(place);
        }
        let l = self.locate(cid, true)?;
        let rank = l.rank + (0..l.cohort).map(|t| self.count(t, l.job)).sum::<usize>();
        Some((l.job, rank))
    }
    pub fn resolve(&self, j: usize, mut n: usize) -> Option<u32> {
        if let Some(p) = self.probe(|m| usize::from(m.job) == j && usize::from(m.rank) == n) {
            return Some(p.id);
        }
        if j >= JOBS {
            return None;
        }
        for t in 0..4 {
            let len = self.count(t, j);
            if n < len {
                return self.select(
                    Locator {
                        cohort: t,
                        job: j,
                        rank: n,
                    },
                    true,
                );
            }
            n -= len;
        }
        None
    }
    pub fn check(&self) -> bool {
        let mut ranks = [0usize; JOBS];
        let mut found = 0;
        if let Some(p) = self.pins.as_ref() {
            if p.iter()
                .enumerate()
                .any(|(i, e)| p[..i].iter().any(|m| m.id == e.id))
            {
                return false;
            }
        }
        for t in 0..4 {
            let mut counts = [0; 64];
            for i in 0..LENGTH[t] {
                let cid = id(t, i);
                let j = founder_job(cid);
                if let Some(p) = self.pins.as_ref() {
                    if let Some(m) = p.iter().find(|m| m.id == cid) {
                        if (usize::from(m.job), usize::from(m.rank)) != (j, ranks[j]) {
                            return false;
                        }
                        found += 1;
                    }
                    ranks[j] += 1;
                }
                if self.planes.is_some() && self.job(cid) != Some(j) {
                    return false;
                }
                counts[j] += 1;
                if (i % 2048 == 2047 || i + 1 == LENGTH[t])
                    && self.sums[PAGE_BASE[t] + i / 2048] != counts
                {
                    return false;
                }
            }
            let n = LENGTH[t] % 64;
            if n > 0
                && self.planes.is_some()
                && self.planes.as_ref().unwrap()[LABEL_BASE[t] + LENGTH[t] / 64]
                    .iter()
                    .any(|&w| w >> n != 0)
            {
                return false;
            }
        }
        found == if self.pins.is_some() { 12 } else { 0 }
    }
    #[cfg(test)]
    pub fn tamper_checks(&mut self) {
        assert!(self.check());
        self.planes.as_mut().unwrap()[0][2] ^= 1;
        assert!(!self.check());
        self.planes.as_mut().unwrap()[0][2] ^= 1;
        self.sums[35][17] ^= 1;
        assert!(!self.check());
        self.sums[35][17] ^= 1;
        self.planes.as_mut().unwrap()[1562][0] ^= 1 << 63;
        assert!(!self.check());
        self.planes.as_mut().unwrap()[1562][0] ^= 1 << 63;
        assert!(self.check());
    }
}

pub fn residents() -> impl Iterator<Item = u32> {
    (0..4).flat_map(|cohort| (0..LENGTH[cohort]).map(move |i| id(cohort, i)))
}

// One optimistic physical row per interval plus one per hole. Unlimited
// length, masks, slots and free ordering make this a LOWER bound only.
#[derive(Default, Debug, Eq, PartialEq)]
pub struct Bound {
    pub blocks: usize,
    pub relaxed: usize,
}

fn interval_bound(labels: impl Iterator<Item = usize>) -> Bound {
    let mut previous = usize::MAX;
    let mut best = [i32::MAX; 256];
    let mut count = [0; 256];
    let (mut blocks, mut paid) = (0, 0);
    for (i, c) in labels.enumerate() {
        blocks += usize::from(previous != c);
        previous = c;
        // Trim any leading/trailing hole into the same-cost singleton.
        // The final chosen interval can start and end at an occurrence of c.
        let i = i32::try_from(i).unwrap();
        best[c] = best[c].min(paid - i + count[c]);
        count[c] += 1;
        paid = (paid + 1).min(best[c] + i + 2 - count[c]);
    }
    Bound {
        blocks,
        relaxed: paid as usize,
    }
}

pub fn fragmentation(seed: u64) -> [Bound; 3] {
    // Intervals cannot cross cohort boundaries. Even the relaxed packing
    // must respect that cut. Test four departure classes, jobs and homes.
    std::array::from_fn(|mode| {
        let mut total = Bound::default();
        for cohort in 0..4 {
            let page = LifeBucket::confirmed_absent(id(cohort, 0) >> 15).unwrap();
            let labels = (0..LENGTH[cohort]).map(|l| {
                let row = eval_cold_bio_chain(seed, id(cohort, l), 0, Some(page)).unwrap();
                (match mode {
                    0 => row.job % 4,
                    1 => row.job,
                    _ => row.home,
                }) as usize
            });
            let all = interval_bound(labels);
            total.blocks += all.blocks;
            total.relaxed += all.relaxed;
        }
        total
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_dynamic_program_matches_all_endpoints_and_classes() {
        fn slow(labels: &[usize]) -> usize {
            let mut dp = vec![0; labels.len() + 1];
            for end in 1..=labels.len() {
                dp[end] = end;
                for start in 0..end {
                    for c in 0..3 {
                        let holes = labels[start..end].iter().filter(|&&v| v != c).count();
                        dp[end] = dp[end].min(dp[start] + 1 + holes);
                    }
                }
            }
            dp[labels.len()]
        }
        for n in 0..=9 {
            for mut code in 0..3usize.pow(n) {
                let labels = (0..n)
                    .map(|_| {
                        let v = code % 3;
                        code /= 3;
                        v
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    interval_bound(labels.iter().copied()).relaxed,
                    slow(&labels)
                );
            }
        }
    }

    #[test]
    fn exact_pins_and_general_fallback() {
        let (mut index, _) = crate::cohorts::Anchors::fused();
        assert!(index.check());
        for m in **index.pins.as_ref().unwrap() {
            let pair = (usize::from(m.job), usize::from(m.rank));
            assert_eq!(index.resolve(pair.0, pair.1), Some(m.id));
            assert_eq!(index.position(m.id), Some(pair));
        }
        assert_eq!(index.meter().hits, 24);
        assert_eq!(index.meter().labels, 0);
        let person = id(1, 2047);
        let (job, r) = index.position(person).unwrap();
        assert_eq!(index.resolve(job, r), Some(person));
        assert_eq!(index.meter().labels, 4096);
        assert_eq!(index.resolve(job, usize::MAX), None);
        index.pins.as_mut().unwrap()[0].rank += 1;
        assert!(!index.check());
    }

    #[test]
    fn founding_position_in_both_directions_and_build_modes() {
        let mut index = Census::build();
        index.tamper_checks();
        for cid in [
            0,
            1,
            u32::MAX,
            MESO + REMOTE as u32,
            MESO + 3 * COHORT - 1,
            MESO + 3 * COHORT + 25_000,
        ] {
            for mode in [false, true] {
                assert_eq!(index.locate(cid, mode), None);
            }
        }
        let mut counts = [[0; JOBS]; 4];
        for cid in residents() {
            let cohort = (cid >> 15) as usize - (1 << 16);
            let job = founder_job(cid);
            let r = Locator {
                cohort,
                job,
                rank: counts[cohort][job],
            };
            for stored in [true, false] {
                assert_eq!(index.locate(cid, stored), Some(r));
                assert_eq!(index.select(r, stored), Some(cid));
            }
            counts[cohort][job] += 1;
        }
        for cohort in 0..4 {
            for job in 0..JOBS {
                let rank = counts[cohort][job];
                assert_eq!(index.count(cohort, job), rank);
                assert_eq!(index.select(Locator { cohort, job, rank }, true), None);
            }
        }
    }
}
