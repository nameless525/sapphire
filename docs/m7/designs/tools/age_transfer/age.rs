//! Reversible permutation of two dense segments and their sparse exceptions.
//! Rank edits come only from a validated roster projection. The local record
//! contains neither the identities nor the authority to make that change.
use crate::{Check, BASE, EXT, K, LOG, MAX, MICRO, STRIPE, STRIPES, WIDE};
use std::mem::size_of;

pub(crate) const SPANS: usize = 2 * K - 1;
/// A one-based Micro slot, its opening byte, the promoted byte, the old
/// nonresident rank of the promotion and the new rank of the eviction.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub(crate) struct Pair {
    pub slot: u16,
    pub base: u8,
    pub ext: u8,
    pub drop: u32,
    pub gain: u32,
}
const _: () = assert!(size_of::<Pair>() == 12);

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Shift {
    pub src: u32,
    pub dst: u32,
    pub n: u32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Plan {
    n: u32,
    k: u16,
    count: u16,
    pairs: [Pair; K],
    spans: [Shift; SPANS],
}
const _: () = assert!(size_of::<Plan>() == 356);

fn insert(a: &mut [u32; K], n: usize, x: u32) -> Check<()> {
    let mut i = n;
    while i > 0 && a[i - 1] > x {
        a[i] = a[i - 1];
        i -= 1;
    }
    demand!(i == 0 || a[i - 1] != x, "duplicate rank");
    a[i] = x;
    Ok(())
}

impl Plan {
    pub fn new(n: usize, pairs: &[Pair]) -> Check<Self> {
        demand!(pairs.len() <= K, "capacity");
        let mut plan = Self::default();
        plan.pairs[..pairs.len()].copy_from_slice(pairs);
        plan.build(n, pairs.len())?;
        Ok(plan)
    }

    // The fixed input bank doubles as decode scratch. Expose its logical
    // extent only after every rank, slot and interval has been checked.
    fn build(&mut self, n: usize, k: usize) -> Check<()> {
        self.k = 0;
        self.n = 0;
        self.count = 0;
        demand!(k <= K && k <= n && n <= MAX, "capacity");
        let mut deleted = [0; K];
        let mut inserted = [0; K];
        let mut previous = 0;
        for (i, p) in self.pairs[..k].iter().enumerate() {
            demand!(
                p.slot > previous
                    && usize::from(p.slot) <= MICRO
                    && p.drop < n as u32
                    && p.gain < n as u32,
                "pair"
            );
            previous = p.slot;
            insert(&mut deleted, i, p.drop)?;
            insert(&mut inserted, i, p.gain)?;
        }
        let mut count = 0;
        // Remove the number of preceding holes. These two sorted lists
        // now refer to the *same* survivors. Coincident breaks can repeat.
        for i in 0..k {
            deleted[i] -= i as u32;
            inserted[i] -= i as u32;
        }
        let end = (n - k) as u32;
        let (mut i, mut j, mut pos) = (0, 0, 0);
        while pos < end {
            while i < k && deleted[i] == pos {
                i += 1;
            }
            while j < k && inserted[j] == pos {
                j += 1;
            }
            let next =
                (if i < k { deleted[i] } else { end }).min(if j < k { inserted[j] } else { end });
            demand!(pos < next && next <= end, "survivor interval");
            if i != j {
                demand!(count < SPANS, "span bound");
                self.spans[count] = Shift {
                    src: pos + i as u32,
                    dst: pos + j as u32,
                    n: next - pos,
                };
                count += 1;
            }
            pos = next;
        }
        self.count = count as u16;
        self.k = k as u16;
        self.n = n as u32;
        Ok(())
    }

    pub fn population(&self) -> usize {
        self.n as usize
    }
    pub fn pairs(&self) -> &[Pair] {
        &self.pairs[..usize::from(self.k)]
    }
    pub fn shifts(&self) -> &[Shift] {
        &self.spans[..usize::from(self.count)]
    }
    pub fn bytes(&self) -> usize {
        self.shifts().iter().map(|s| s.n as usize).sum::<usize>() + self.pairs().len()
    }
    pub fn reversed(&self) -> Self {
        let mut inverse = self.clone();
        for p in &mut inverse.pairs[..usize::from(self.k)] {
            std::mem::swap(&mut p.drop, &mut p.gain);
            std::mem::swap(&mut p.base, &mut p.ext);
        }
        for s in &mut inverse.spans[..usize::from(self.count)] {
            std::mem::swap(&mut s.src, &mut s.dst);
        }
        inverse
    }

    /// Stable survivor order makes this memmove schedule safe. Reverse the
    /// schedule *and* the copies when unwinding a prefix under the same fence.
    pub fn ordered(&self, order: &mut [u8; SPANS]) -> usize {
        let mut n = 0;
        for (i, s) in self.shifts().iter().enumerate() {
            if s.dst < s.src {
                order[n] = i as u8;
                n += 1;
            }
        }
        for (i, s) in self.shifts().iter().enumerate().rev() {
            if s.dst > s.src {
                order[n] = i as u8;
                n += 1;
            }
        }
        n
    }

    /// Local bytes only. The trailer is deliberately unassigned.
    pub fn encode(&self, dst: &mut [u8]) -> Check<usize> {
        if self.k == 0 {
            return Ok(0);
        }
        let len = 12 * self.pairs().len();
        demand!(dst.len() >= len + 8, "log full");
        for (pair, row) in self.pairs().iter().zip(dst[..len].as_chunks_mut::<12>().0) {
            row[0..2].copy_from_slice(&pair.slot.to_le_bytes());
            row[2] = pair.base;
            row[3] = pair.ext;
            row[4..8].copy_from_slice(&pair.drop.to_le_bytes());
            row[8..12].copy_from_slice(&pair.gain.to_le_bytes());
        }
        dst[len..len + 4].copy_from_slice(&self.n.to_le_bytes());
        dst[len + 4..len + 6].copy_from_slice(&(3 * self.k).to_le_bytes());
        dst[len + 6..len + 8].copy_from_slice(&[0x41, 0x7f]);
        Ok(len + 8)
    }

    pub fn decode(buf: &[u8], expected: &Self) -> Check<Self> {
        if buf.is_empty() && expected.k == 0 {
            return Ok(expected.clone());
        }
        let mut p = Self::default();
        p.parse_private(buf, expected.population())?;
        demand!(p.pairs() == expected.pairs(), "wrong edge");
        Ok(p)
    }

    /// Shape check for the save writer's own frozen copy. Never use this
    /// alone on an external or replaceable record.
    pub fn parse_private(&mut self, buf: &[u8], expected_n: usize) -> Check<()> {
        // This buffer is reused across the whole pass. Even an invalid
        // trailer must invalidate the previously decoded logical extent.
        self.k = 0;
        self.n = 0;
        self.count = 0;
        demand!(
            (20..=LOG).contains(&buf.len()) && (buf.len() - 8).is_multiple_of(12),
            "log width"
        );
        let len = buf.len() - 8;
        let n = u32::from_le_bytes(buf[len..len + 4].try_into().unwrap()) as usize;
        demand!(
            buf[len + 6..] == [0x41, 0x7f]
                && n == expected_n
                && usize::from(u16::from_le_bytes(
                    buf[len + 4..len + 6].try_into().unwrap()
                )) == len / 4,
            "wrong header"
        );
        for (p, row) in self.pairs.iter_mut().zip(buf[..len].as_chunks::<12>().0) {
            *p = Pair {
                slot: u16::from_le_bytes(row[..2].try_into().unwrap()),
                base: row[2],
                ext: row[3],
                drop: u32::from_le_bytes(row[4..8].try_into().unwrap()),
                gain: u32::from_le_bytes(row[8..12].try_into().unwrap()),
            };
        }
        self.build(n, len / 12)
    }

    /// Exact set of *written* stripes, including writes that reproduce the
    /// same byte. The ordinary dirty owner may add further obligations.
    pub fn writes(&self, wide_used: usize) -> Check<[u64; 4]> {
        demand!(wide_used <= WIDE, "overflow count");
        if self.k == 0 {
            return Ok([0; 4]);
        }
        let mut bits = [0u64; 4];
        let mut mark = |row: usize| {
            let stripe = row / STRIPE;
            bits[stripe / 64] |= 1 << (stripe % 64);
        };
        for s in self.shifts() {
            let lo = (BASE + s.dst as usize) / STRIPE;
            let hi = (BASE + (s.dst + s.n - 1) as usize) / STRIPE;
            for stripe in lo..=hi {
                mark(stripe * STRIPE);
            }
        }
        for p in self.pairs() {
            mark(usize::from(p.slot) - 1);
            mark(BASE + p.gain as usize);
        }
        // Separate overflow owner. Model a stripe-aligned opening.
        for i in 0..(wide_used * size_of::<Overflow>()).div_ceil(STRIPE) {
            mark((STRIPES + i) * STRIPE);
        }
        Ok(bits)
    }
}

/// Layout of IM5 AncientEpochOverflow6. Flags travel unchanged.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Overflow {
    pub hi: u16,
    pub row: [u8; 3],
    pub flags: u8,
}
const _: () = assert!(size_of::<Overflow>() == 6 && std::mem::align_of::<Overflow>() == 2);
impl Overflow {
    pub fn index(&self) -> u32 {
        u32::from_le_bytes([self.row[0], self.row[1], self.row[2], 0])
    }
    pub fn moved(&self, i: u32) -> Self {
        debug_assert!(i < (BASE + EXT) as u32);
        let b = i.to_le_bytes();
        Self {
            row: [b[0], b[1], b[2]],
            ..*self
        }
    }
}

pub(crate) type Stage = [Overflow; WIDE];

/// The harness allocates the authoritative columns once. No kernel resizes
/// or allocates them. A 255 without an exception always needs pinned evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dense {
    /// Logical occupancy supplied by the pinned age owner, independent of
    /// the directory. Zero is also a valid age, so scanning bytes cannot infer it.
    pub population: usize,
    pub base: Vec<u8>,
    pub ext: Vec<u8>,
    pub wide: Stage,
    pub used: usize,
}
impl Dense {
    pub fn dimensions(&self) -> Check<()> {
        demand!(
            self.base.len() == BASE && self.ext.len() == EXT && self.used <= WIDE,
            "dimensions"
        );
        Ok(())
    }

    /// Off-step validation of the projected columns. The caller separately
    /// certifies vacancies, occupancy, flags and exact ages from owner records.
    pub fn opening(&self, n: usize) -> Check<()> {
        self.dimensions()?;
        demand!(
            n <= MAX
                && self.base[MICRO..]
                    .iter()
                    .chain(&self.ext[n..])
                    .all(|&x| x == 0),
            "padding"
        );
        demand!(
            self.wide[self.used..]
                .iter()
                .all(|x| *x == Overflow::default()),
            "unused overflow"
        );
        demand!(self.population == n, "stale population");
        let mut prev = None;
        for s in &self.wide[..self.used] {
            prev = Some(self.validated_row(s, prev)?);
        }
        Ok(())
    }

    // Used by both off-step opening validation and the fused hot projection.
    // The off-step path needs no temporary stage or empty Plan.
    fn validated_row(&self, s: &Overflow, prev: Option<u32>) -> Check<u32> {
        let row = s.index();
        demand!(s.hi >= 255 && prev.is_none_or(|r| r < row), "bad overflow");
        if row < BASE as u32 {
            demand!(
                row < MICRO as u32 && self.base[row as usize] == 255,
                "base overflow"
            );
        } else {
            let rank = row as usize - BASE;
            demand!(
                rank < self.population && self.ext[rank] == 255,
                "ext overflow"
            );
        }
        Ok(row)
    }
}

/// The non-crossing exceptions stay ordered under the strictly increasing
/// survivor map. Sort only the <= 2*k crossing records and merge backwards.
fn check(d: &Dense, p: &Plan, stage: &mut Stage) -> Check<()> {
    d.dimensions()?;
    demand!(d.population == p.population(), "stale population");
    let pairs = p.pairs();
    for e in pairs {
        demand!(
            d.base[usize::from(e.slot) - 1] == e.base && d.ext[e.drop as usize] == e.ext,
            "stale ages"
        );
    }
    if d.used == 0 {
        return Ok(());
    }
    let mut crossing = [Overflow::default(); 2 * K];
    let mut xc = 0;
    let mut by_drop = [0u8; K];
    for i in 0..pairs.len() {
        let mut j = i;
        while j > 0 && pairs[by_drop[j - 1] as usize].drop > pairs[i].drop {
            by_drop[j] = by_drop[j - 1];
            j -= 1;
        }
        by_drop[j] = i as u8;
    }
    let (mut resident, mut remote, mut span, mut kept) = (0, 0, 0, 0);
    let mut prev = None;
    let spans = p.shifts();
    for s in &d.wide[..d.used] {
        let row = d.validated_row(s, prev)?;
        prev = Some(row);
        let mut to = row;
        let mut cross = false;
        if row < BASE as u32 {
            while resident < pairs.len() && u32::from(pairs[resident].slot) < row + 1 {
                resident += 1;
            }
            if resident < pairs.len() && u32::from(pairs[resident].slot) == row + 1 {
                to = BASE as u32 + pairs[resident].gain;
                cross = true;
            }
        } else {
            let rank = row - BASE as u32;
            while remote < pairs.len() && pairs[by_drop[remote] as usize].drop < rank {
                remote += 1;
            }
            if remote < pairs.len() && pairs[by_drop[remote] as usize].drop == rank {
                to = u32::from(pairs[by_drop[remote] as usize].slot) - 1;
                cross = true;
            } else {
                while span < spans.len() && spans[span].src + spans[span].n <= rank {
                    span += 1;
                }
                if span < spans.len() && spans[span].src <= rank {
                    to = BASE as u32 + spans[span].dst + (rank - spans[span].src);
                }
            }
        }
        if cross {
            let mut j = xc;
            while j > 0 && crossing[j - 1].index() > to {
                crossing[j] = crossing[j - 1];
                j -= 1;
            }
            crossing[j] = s.moved(to);
            xc += 1;
        } else {
            stage[kept] = s.moved(to);
            kept += 1;
        }
    }
    while xc > 0 {
        let j = kept + xc - 1;
        if kept > 0 && stage[kept - 1].index() > crossing[xc - 1].index() {
            kept -= 1;
            stage[j] = stage[kept];
        } else {
            xc -= 1;
            stage[j] = crossing[xc];
        }
    }
    Ok(())
}

fn shift(d: &mut [u8], s: Shift, reverse: bool) {
    let (a, b) = if reverse {
        (s.dst, s.src)
    } else {
        (s.src, s.dst)
    };
    d.copy_within(a as usize..(a + s.n) as usize, b as usize);
}

/// One indivisible operation per memmove, pair write, or overflow swap.
/// Interrupts are injected at operation boundaries while readers are fenced.
/// On error the entire live opening survives. The stage is disposable.
pub(crate) fn apply(
    d: &mut Dense,
    p: &Plan,
    stage: &mut Stage,
    interrupt: Option<usize>,
) -> Check<()> {
    check(d, p, stage)?;
    let mut order = [0; SPANS];
    let count = p.ordered(&mut order);
    let stop = interrupt.unwrap_or(usize::MAX);
    let done = count.min(stop);
    for &id in &order[..done] {
        shift(&mut d.ext, p.spans[id as usize], false);
    }
    let pairs = p.pairs();
    for e in pairs.iter().take(stop.saturating_sub(count)) {
        d.ext[e.gain as usize] = e.base;
        d.base[usize::from(e.slot) - 1] = e.ext;
    }
    let swapped = if pairs.is_empty() {
        0
    } else {
        d.used.min(stop.saturating_sub(count + pairs.len()))
    };
    stage[..swapped].swap_with_slice(&mut d.wide[..swapped]);
    if interrupt.is_some() {
        stage[..swapped].swap_with_slice(&mut d.wide[..swapped]);
        for &id in order[..done].iter().rev() {
            shift(&mut d.ext, p.spans[id as usize], true);
        }
        // A partial shift may already have overwritten a deleted lane.
        for e in pairs {
            d.ext[e.drop as usize] = e.ext;
            d.base[usize::from(e.slot) - 1] = e.base;
        }
        return Err("interrupted");
    }
    Ok(())
}
