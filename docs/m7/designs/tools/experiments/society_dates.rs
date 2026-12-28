#![forbid(unsafe_code)]
// D33 frozen single-period DA calendar. No funding, approval, or device claims.
// rustc +1.99.0 --edition=2024 -O designs/tools/experiments/society_dates.rs -o /tmp/m7-dates
// /tmp/m7-dates --bench
// /tmp/m7-dates --close
// /tmp/m7-dates --uniform
// rustc +1.99.0 --edition=2024 -O --test designs/tools/experiments/society_dates.rs -o /tmp/m7-dates-tests
// /tmp/m7-dates-tests
use std::{array, hint::black_box, mem::MaybeUninit, time::Instant};
#[path = "society_close.rs"]
mod close;

const N: usize = 1280;
const EMPTY: u32 = u32::MAX; // preflight below excludes terminal horizons
type Dates = [u32; N];
type Tape = Vec<u64>;

// The native fixtures use EMPTY as a sentinel. Every visited day is
// strictly below days, so this also bounds the final rearm and each lap.
fn validate_horizon(days: u32, period: u32, jump: u32) {
    assert!(days > 0 && period > 0 && jump > 0, "invalid date interval");
    assert!(
        u64::from(days) + u64::from(period) < u64::from(EMPTY),
        "unsupported date horizon"
    );
}

fn cut(day: u32, days: u32, jump: u32) -> u32 {
    // Clamp only the requested span. A deadline itself must never saturate.
    day + jump.min(days - day)
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    period: u32,
    days: u32,
    jump: u32,
    start: Dates,
}

impl Case {
    // Edits between batches, before payment on that day. A suspended quay
    // contract and a later, separately admitted, ridge contract use distinct slots.
    fn boundary(&self, d: u32) -> bool {
        self.days == 3650 && matches!(d, 365 | 730 | 1095 | 2920)
    }

    fn open(&self, d: u32, dates: &mut Dates) {
        match d {
            365 => dates[0] = EMPTY,
            1095 => dates[1] = d,
            _ => (), // reload only
        }
    }
}

// All controls publish the same packed (day, slot) pairs before rearming.
struct Batch<'a> {
    today: u32,
    period: u32,
    out: &'a mut Tape,
}

impl Batch<'_> {
    #[inline]
    fn expand(&mut self, i: usize, mut d: u32) -> u32 {
        while d <= self.today {
            assert!(self.out.len() < N);
            self.out.push((u64::from(d) << 32) | i as u64);
            d += self.period;
        }
        d
    }
}

// Existing 16-lane child bounds and packed modes. With frozen membership
// and no edits within a run, there are no dirty groups before the next rebuild.
struct Directory {
    minima: [u32; 20],
    bounds: [u32; 80],
    modes: u64,
}

impl Directory {
    fn sweep<const S: usize>(&mut self, dates: &[u32; S], mut batch: Option<&mut Batch>) -> u32 {
        assert!(S <= N && S % 16 == 0);
        let mut root = EMPTY;
        for g in 0..S.div_ceil(64) {
            let day = batch.as_ref().map_or(EMPTY, |b| b.today);
            if self.minima[g] > day {
                root = root.min(self.minima[g]);
                continue;
            }
            let mode = (self.modes >> (2 * g)) & 3;
            let (mut lo, mut hi, mut peak) = (EMPTY, 0, 0);
            let mut children = [0; 4];
            let count = (S / 16 - 4 * g).min(4);
            for (j, child) in children[..count].iter_mut().enumerate() {
                let b = 4 * g + j;
                *child = self.bounds[b];
                if mode == 2 && *child > day {
                    peak = EMPTY; // cannot certify equality over a skipped block
                } else {
                    *child = EMPTY;
                    for i in b * 16..b * 16 + 16 {
                        let mut d = if mode == 1 { self.minima[g] } else { dates[i] };
                        if let Some(work) = &mut batch {
                            d = work.expand(i, d);
                        }
                        *child = (*child).min(d);
                        peak = peak.max(d);
                    }
                }
                lo = lo.min(*child);
                hi = hi.max(*child);
            }
            let next = if lo == peak && lo < EMPTY {
                1
            } else if lo == hi {
                0
            } else {
                self.bounds[4 * g..4 * g + count].copy_from_slice(&children[..count]);
                2
            };
            self.modes = (self.modes & !(3 << (2 * g))) | (next << (2 * g));
            self.minima[g] = lo;
            root = root.min(lo);
        }
        root
    }
}

#[derive(Clone, Copy)]
enum Proof {
    Equal,
    Mask,
    Repeat,
    Columns,
    Ring(usize),
    Scan,
}

fn presence<const S: usize>(dates: &[u32; S], bits: &mut [u32; 40]) -> (Proof, u32) {
    assert!(S <= N && S % 32 == 0);
    let mut low = EMPTY;
    for (word, chunk) in bits.iter_mut().zip(dates.chunks_exact(32)) {
        let mut mask = 0;
        for (i, &d) in chunk.iter().enumerate() {
            mask |= u32::from(d != EMPTY) << i;
            low = low.min(d);
        }
        *word = mask;
    }
    (Proof::Mask, low)
}

fn classify<const S: usize>(dates: &[u32; S], period: u32, bits: &mut [u32; 40]) -> (Proof, u32) {
    if dates.contains(&EMPTY) {
        return presence(dates, bits);
    }
    if dates[16..] == dates[..S - 16] {
        let tile = &dates[..16];
        return if tile.iter().all(|d| *d == tile[0]) {
            (Proof::Equal, tile[0])
        } else {
            (Proof::Repeat, *tile.iter().min().unwrap())
        };
    }
    let start = dates
        .windows(2)
        .position(|p| p[0] > p[1])
        .map_or(0, |i| i + 1);
    let wraps = start != 0;
    if (!wraps || dates[S - 1] <= dates[0] && dates[start..].is_sorted())
        && dates[if wraps { start - 1 } else { S - 1 }] - dates[start] < period
    {
        return (Proof::Ring(start), dates[start]);
    }
    (Proof::Scan, *dates.iter().min().unwrap())
}

// The fixed periods and static live sets here preserve the proof between
// boundaries. SCAN stays conservative even if a better shape develops.
fn sweep<const S: usize>(
    proof: &mut Proof,
    dates: &[u32; S],
    bits: &[u32; 40],
    root: u32,
    work: &mut Batch,
) -> u32 {
    let mut next = EMPTY;
    match proof {
        Proof::Equal => {
            for i in 0..S {
                next = work.expand(i, root);
            }
        }
        Proof::Ring(cursor) => {
            let start = *cursor;
            for j in 0..S {
                let i = (start + j) % S;
                let d = work.expand(i, dates[i]);
                if d < next {
                    next = d;
                    *cursor = i;
                }
                if dates[i] > work.today {
                    break;
                }
            }
        }
        Proof::Repeat => {
            let mut due = 0u16;
            for (j, &d) in dates[..16].iter().enumerate() {
                if d <= work.today {
                    due |= 1 << j;
                } else {
                    next = next.min(d);
                }
            }
            for base in (0..S).step_by(16) {
                let mut mask = due;
                while mask != 0 {
                    let j = mask.trailing_zeros() as usize;
                    next = next.min(work.expand(base + j, dates[j]));
                    mask &= mask - 1;
                }
            }
        }
        Proof::Columns => {
            for j in 0..16 {
                let d = dates[j];
                if d > work.today {
                    next = next.min(d);
                } else {
                    for i in (j..S).step_by(16) {
                        next = next.min(work.expand(i, d));
                    }
                }
            }
        }
        Proof::Mask => {
            for (w, &word) in bits[..S / 32].iter().enumerate() {
                let mut mask = word;
                while mask != 0 {
                    let i = w * 32 + mask.trailing_zeros() as usize;
                    next = next.min(work.expand(i, dates[i]));
                    mask &= mask - 1;
                }
            }
        }
        Proof::Scan => {
            for (i, &d) in dates.iter().enumerate() {
                next = next.min(work.expand(i, d));
            }
        }
    }
    next
}

#[derive(Clone, Copy, PartialEq)]
enum Plan {
    Flat,
    Equal,
    Groups,
    Mask,
    Adaptive,
    Columns,
    Cycle,
}
use Plan::*;

// At most 80 live DA contracts spanning less than one common period.
// Every later period has exactly the same (day, stable slot) order.
// Exceeding either limit uses the regular unindexed path for this epoch.
#[derive(Default)]
struct Cursor {
    len: u16,
    head: u16,
}

impl Cursor {
    fn build(&mut self, dates: &Dates, period: u32, slots: &mut [u16; 80]) -> u32 {
        *self = Self::default();
        for (i, &d) in dates.iter().enumerate() {
            if d == EMPTY {
                continue;
            }
            if usize::from(self.len) == slots.len() {
                self.len = 0;
                return *dates.iter().min().unwrap();
            }
            slots[usize::from(self.len)] = i as u16;
            self.len += 1;
        }
        if self.len == 0 {
            return EMPTY;
        }
        let active = &mut slots[..usize::from(self.len)];
        active.sort_unstable_by_key(|&i| (dates[i as usize], i));
        let first = dates[active[0] as usize];
        if dates[active[usize::from(self.len) - 1] as usize] - first >= period {
            self.len = 0;
        }
        first
    }

    fn visit(&mut self, dates: &Dates, slots: &[u16; 80], work: &mut Batch) -> u32 {
        let opening = usize::from(self.head);
        let mut head = opening;
        let mut advance = 0;
        loop {
            let i = slots[head] as usize;
            let due = dates[i] + advance;
            if due > work.today {
                self.head = head as u16;
                return due;
            }
            assert!(work.out.len() < N);
            work.out.push((u64::from(due) << 32) | i as u64);
            head += 1;
            if head == usize::from(self.len) {
                head = 0;
            }
            if head == opening {
                advance += work.period;
            }
        }
    }
}

/// Exact `272 B` safe-Rust radix-16 8-level intrusive hierarchical timing wheel (`BUG-SL-01`).
/// `L0 = 1 tick` .. `L7 = 16^7 ticks`: the horizon of the wheel levels is `2^32` ticks (`136.19 years` at
/// `1 s` resolution). Later dates wait in the far list of the `W11` wheel. The dates here are `u32`, so this
/// copy has none. Zero `unsafe`, branchless XOR-prefix level selection (`due ^ now`).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
struct CompactHhTwR16 {
    buckets: [[u16; 16]; 8],
    lvl_mask: [u16; 8],
}

const _: () = assert!(size_of::<CompactHhTwR16>() == 272);
const TW_NONE: u16 = u16::MAX;

impl CompactHhTwR16 {
    const fn new() -> Self {
        Self {
            buckets: [[TW_NONE; 16]; 8],
            lvl_mask: [0u16; 8],
        }
    }

    #[inline(always)]
    fn clear(&mut self) {
        self.lvl_mask = [0u16; 8];
    }

    /// 3-instruction branchless XOR-prefix level & bucket selection for any `due >= now`.
    /// Because `due >= now`, at the highest differing nibble `lvl`, `(due >> (lvl*4)) & 0xF`
    /// is strictly greater than `(now >> (lvl*4)) & 0xF` (or equal when `due == now`, `lvl == 0`).
    #[inline(always)]
    fn level_bucket(due: u32, now: u32) -> (usize, usize) {
        let diff = due ^ now;
        let lvl = if diff == 0 {
            0
        } else {
            ((31 - diff.leading_zeros()) >> 2) as usize
        };
        let bkt = ((due >> (lvl << 2)) & 0xF) as usize;
        (lvl, bkt)
    }

    #[inline(always)]
    fn insert(&mut self, next: &mut [u16], slot: u16, due: u32, now: u32) {
        let (lvl, bkt) = Self::level_bucket(due, now);
        let bit = 1u16 << bkt;
        let prev = if (self.lvl_mask[lvl] & bit) == 0 {
            TW_NONE
        } else {
            self.buckets[lvl][bkt]
        };
        next[slot as usize] = prev;
        self.buckets[lvl][bkt] = slot;
        self.lvl_mask[lvl] |= bit;
    }

    /// Returns `(lvl, bkt, bucket_start_time)` for the earliest non-empty bucket >= `now`, or `None`.
    #[inline(always)]
    fn next_bucket(&self, now: u32) -> Option<(usize, usize, u32)> {
        for lvl in 0..8 {
            let m = self.lvl_mask[lvl];
            if m != 0 {
                let bkt = m.trailing_zeros() as usize;
                let shift = lvl << 2;
                let keep_hi = if lvl == 7 { 0u32 } else { now & !((1u32 << (shift + 4)) - 1) };
                let start = keep_hi | ((bkt as u32) << shift);
                return Some((lvl, bkt, start));
            }
        }
        None
    }

    /// Pops the chain at `(lvl, bkt)` and clears its occupancy bit.
    #[inline(always)]
    fn take_bucket(&mut self, lvl: usize, bkt: usize) -> u16 {
        self.lvl_mask[lvl] &= !(1u16 << bkt);
        let head = self.buckets[lvl][bkt];
        self.buckets[lvl][bkt] = TW_NONE;
        head
    }
}

enum TwMode {
    Empty,
    Uniform,
    Ring,
    PeriodicCsr,
    Wheel,
}

struct TimeWheel<const S: usize> {
    mode: TwMode,
    period: u32,
    live: u16,
    next_day: u32,
    // PeriodicCsr fields (period <= 64, spread < period)
    min_day: u32,
    cur_day: u32,
    cur_r: u32,
    occ_mask: u64,
    offsets: [u16; 65],
    // Safe intrusive next-slot / CSR backing array (zero unsafe, zero MaybeUninit!)
    aux: [u16; S],
    // Exact 272 B 8-level radix-16 wheel
    now: u32,
    wheel: CompactHhTwR16,
}

impl<const S: usize> TimeWheel<S> {
    const fn new() -> Self {
        Self {
            mode: TwMode::Empty,
            period: 0,
            live: 0,
            next_day: EMPTY,
            min_day: EMPTY,
            cur_day: 0,
            cur_r: 0,
            occ_mask: 0,
            offsets: [0u16; 65],
            aux: [TW_NONE; S],
            now: 0,
            wheel: CompactHhTwR16::new(),
        }
    }

    #[inline(always)]
    fn init_in_place(slot: &mut MaybeUninit<Self>) -> &mut Self {
        slot.write(Self::new())
    }

    fn rebuild(&mut self, dates: &[u32; S], cur_day: u32, period: u32) {
        assert!(S >= 16 && S % 16 == 0, "TimeWheel requires S >= 16 and S % 16 == 0");
        self.period = period;
        let first_d = dates[0];
        let check_periodic = period > 0 && period <= 64;

        // Fast check for monotonic Ring (e.g., ordered 0,1,2,...).
        if !check_periodic && first_d != EMPTY && dates[0] <= dates[1] {
            if dates.is_sorted() && dates[S - 1] != EMPTY && dates[S - 1] - first_d < period {
                self.mode = TwMode::Ring;
                self.live = 0;
                self.min_day = first_d;
                return;
            }
        }

        let mut min_d = EMPTY;
        let mut max_d = 0u32;
        let mut any_nf = false;
        for &d in dates.iter() {
            if d != first_d {
                any_nf = true;
            }
            if d == EMPTY {
                continue;
            }
            if d < min_d {
                min_d = d;
            }
            if d > max_d {
                max_d = d;
            }
        }

        if min_d == EMPTY {
            self.mode = TwMode::Empty;
            return;
        }
        if first_d != EMPTY && !any_nf {
            self.mode = TwMode::Uniform;
            self.live = S as u16;
            self.next_day = first_d;
            return;
        }
        if check_periodic && first_d != EMPTY && min_d == max_d {
            if let Some(last) = dates.iter().rposition(|&d| d != EMPTY) {
                let n = last + 1;
                if dates[..n].iter().all(|&d| d == first_d) {
                    self.mode = TwMode::Uniform;
                    self.live = n as u16;
                    self.next_day = first_d;
                    return;
                }
            }
        }
        if check_periodic && max_d - min_d < period {
            let p = period as usize;
            let mut counts = [0u16; 64];
            for &d in dates.iter() {
                if d != EMPTY {
                    counts[(d - min_d) as usize] += 1;
                }
            }
            let mut occ_mask = 0u64;
            let mut acc = 0u16;
            for r in 0..p {
                self.offsets[r] = acc;
                if counts[r] != 0 {
                    occ_mask |= 1u64 << r;
                    acc += counts[r];
                }
            }
            self.offsets[p] = acc;
            let mut cursors = self.offsets;
            for (i, &d) in dates.iter().enumerate() {
                if d != EMPTY {
                    let r = (d - min_d) as usize;
                    let pos = cursors[r] as usize;
                    self.aux[pos] = i as u16;
                    cursors[r] = (pos + 1) as u16;
                }
            }
            self.mode = TwMode::PeriodicCsr;
            self.live = acc;
            self.min_day = min_d;
            self.cur_day = min_d;
            self.cur_r = 0;
            self.occ_mask = occ_mask;
            return;
        }

        // General 8-level radix-16 CompactHhTwR16 build (272 B wheel, 0 overflow list).
        self.mode = TwMode::Wheel;
        self.now = cur_day.min(min_d);
        self.wheel.clear();
        for (i, &d) in dates.iter().enumerate() {
            if d != EMPTY {
                self.wheel.insert(&mut self.aux, i as u16, d, self.now);
            }
        }
        self.min_day = min_d;
    }

    fn sync_dates(&self, end_day: u32, dates: &mut [u32; S]) {
        match self.mode {
            TwMode::Empty | TwMode::Wheel | TwMode::Ring => {}
            TwMode::Uniform => {
                dates[..usize::from(self.live)].fill(self.next_day);
            }
            TwMode::PeriodicCsr => {
                let p = u64::from(self.period);
                let mut m = self.occ_mask;
                while m != 0 {
                    let r = m.trailing_zeros();
                    m &= m - 1;
                    let d0 = u64::from(self.min_day) + u64::from(r);
                    let next_d = if d0 >= u64::from(end_day) {
                        d0 as u32
                    } else {
                        (d0 + ((u64::from(end_day) - d0 - 1) / p + 1) * p) as u32
                    };
                    let lo = self.offsets[r as usize] as usize;
                    let hi = self.offsets[r as usize + 1] as usize;
                    for &slot in &self.aux[lo..hi] {
                        dates[slot as usize] = next_d;
                    }
                }
            }
        }
    }

    #[inline(always)]
    fn advance(
        &mut self,
        end: u32,
        dates: &mut [u32; S],
        out: &mut Tape,
        record: &mut impl FnMut(u32, &[u64]),
    ) {
        match self.mode {
            TwMode::Empty => record(end, &[]),
            TwMode::Ring => {
                if end <= self.min_day {
                    record(end, &[]);
                    return;
                }
                let period = self.period;
                let mut cur = self.live as usize;
                out.clear();
                loop {
                    let d = dates[cur];
                    if d >= end {
                        self.min_day = d;
                        self.live = cur as u16;
                        break;
                    }
                    if out.len() == S {
                        record(d, out);
                        out.clear();
                    }
                    out.push((u64::from(d) << 32) | cur as u64);
                    dates[cur] = d + period;
                    cur += 1;
                    if cur == S {
                        cur = 0;
                    }
                }
                record(end, out);
            }
            TwMode::Uniform => {
                if end <= self.next_day {
                    record(end, &[]);
                    return;
                }
                let n_live = usize::from(self.live);
                out.clear();
                while self.next_day < end {
                    if !out.is_empty() && out.len() + n_live > S {
                        record(self.next_day, out);
                        out.clear();
                    }
                    let base = u64::from(self.next_day) << 32;
                    out.extend((0..u64::from(self.live)).map(|i| base | i));
                    self.next_day += self.period;
                }
                record(end, out);
            }
            TwMode::PeriodicCsr => {
                if end <= self.cur_day {
                    record(end, &[]);
                    return;
                }
                let p = self.period;
                let mask = self.occ_mask;
                out.clear();
                while self.cur_day < end {
                    let shifted = mask >> self.cur_r;
                    let (step, fire_r) = if shifted != 0 {
                        let tz = shifted.trailing_zeros();
                        (tz, self.cur_r + tz)
                    } else {
                        let tz = mask.trailing_zeros();
                        (p - self.cur_r + tz, tz)
                    };
                    let fire_day = self.cur_day.saturating_add(step);
                    if fire_day >= end {
                        self.cur_day = fire_day;
                        self.cur_r = fire_r;
                        break;
                    }
                    let lo = self.offsets[fire_r as usize] as usize;
                    let hi = self.offsets[fire_r as usize + 1] as usize;
                    let len = hi - lo;
                    if !out.is_empty() && out.len() + len > S {
                        record(fire_day, out);
                        out.clear();
                    }
                    let base = u64::from(fire_day) << 32;
                    out.extend(self.aux[lo..hi].iter().map(|&s| base | u64::from(s)));
                    self.cur_day = fire_day + 1;
                    let nr = fire_r + 1;
                    self.cur_r = if nr == p { 0 } else { nr };
                }
                record(end, out);
            }
            TwMode::Wheel => {
                if end <= self.min_day {
                    record(end, &[]);
                    return;
                }
                let period = self.period;
                out.clear();
                loop {
                    let Some((lvl, bkt, bkt_start)) = self.wheel.next_bucket(self.now) else {
                        self.min_day = EMPTY;
                        break;
                    };
                    if bkt_start >= end {
                        self.min_day = bkt_start;
                        break;
                    }
                    if lvl > 0 {
                        self.now = bkt_start;
                        let mut cur = self.wheel.take_bucket(lvl, bkt);
                        while cur != TW_NONE {
                            let nxt = self.aux[cur as usize];
                            self.wheel.insert(&mut self.aux, cur, dates[cur as usize], self.now);
                            cur = nxt;
                        }
                        continue;
                    }
                    // lvl == 0: exact firing tick `d = bkt_start < end`.
                    let d = bkt_start;
                    self.now = d;
                    let mut cur = self.wheel.take_bucket(0, bkt);
                    let day_start = out.len();
                    // Collect into a stack-safe chunk if discharging this day would exceed S.
                    let mut day_count = 0usize;
                    {
                        let mut scan = cur;
                        while scan != TW_NONE {
                            day_count += 1;
                            scan = self.aux[scan as usize];
                        }
                    }
                    if !out.is_empty() && out.len() + day_count > S {
                        record(d, out);
                        out.clear();
                    }
                    let day_start = if out.is_empty() { 0 } else { day_start };
                    let base = u64::from(d) << 32;
                    let next_due = d + period;
                    while cur != TW_NONE {
                        let nxt = self.aux[cur as usize];
                        out.push(base | u64::from(cur));
                        dates[cur as usize] = next_due;
                        self.wheel.insert(&mut self.aux, cur, next_due, self.now);
                        cur = nxt;
                    }
                    if out.len() - day_start > 1 {
                        out[day_start..].sort_unstable();
                    }
                }
                record(end, out);
            }
        }
    }
}

fn run(case: &Case, plan: Plan, out: &mut Tape, mut record: impl FnMut(u32, &[u64])) -> Dates {
    validate_horizon(case.days, case.period, case.jump);
    let mut dates = case.start;
    if plan == Adaptive {
        let mut wheel_slot = MaybeUninit::<TimeWheel<N>>::uninit();
        let wheel = TimeWheel::init_in_place(&mut wheel_slot);
        let mut day = 0u32;
        while day < case.days {
            if day == 0 || case.boundary(day) {
                if day != 0 {
                    wheel.sync_dates(day, &mut dates);
                }
                case.open(day, &mut dates);
                wheel.rebuild(&dates, day, case.period);
            }
            let mut end = cut(day, case.days, case.jump);
            if case.days == 3650 {
                for stop in [365, 730, 1095, 2920] {
                    if day < stop {
                        end = end.min(stop);
                        break;
                    }
                }
            }
            wheel.advance(end, &mut dates, out, &mut record);
            day = end;
        }
        wheel.sync_dates(day, &mut dates);
        return dates;
    }
    let mut dir = Directory {
        minima: [0; 20],
        bounds: [0; 80],
        modes: 0,
    };
    let mut bits = [0; 40];
    let mut cursor = Cursor::default();
    let mut slots = [0; 80];
    let mut active = 0usize;
    let (mut root, mut proof, mut day) = (EMPTY, Proof::Scan, 0);
    while day < case.days {
        if day == 0 || case.boundary(day) {
            case.open(day, &mut dates);
            active = dates.iter().filter(|&&d| d != EMPTY).count();
            root = match plan {
                Cycle => cursor.build(&dates, case.period, &mut slots),
                Groups => {
                    dir.modes = 0;
                    dir.minima.fill(0);
                    dir.sweep(&dates, None)
                }
                Mask => {
                    proof = Proof::Mask;
                    presence(&dates, &mut bits).1
                }
                Adaptive | Columns => {
                    let (p, low) = classify(&dates, case.period, &mut bits);
                    proof = if plan == Columns && matches!(p, Proof::Repeat) {
                        Proof::Columns
                    } else {
                        p
                    };
                    low
                }
                Equal | Flat => {
                    proof = if plan == Equal && dates.iter().all(|d| *d == dates[0]) {
                        Proof::Equal
                    } else {
                        Proof::Scan
                    };
                    *dates.iter().min().unwrap()
                }
            };
        }
        let mut end = cut(day, case.days, case.jump);
        if case.days == 3650 {
            for stop in [365, 730, 1095, 2920] {
                if day < stop {
                    end = end.min(stop);
                    break;
                }
            }
        }
        // Bounded streaming chunk discharge (B05): never allow > N events in one batch.
        if end > root && active > 0 {
            let max_laps = (N / active).max(1) as u64;
            let max_span = max_laps
                .saturating_mul(u64::from(case.period))
                .min(u64::from(u32::MAX)) as u32;
            end = end.min(root.saturating_add(max_span));
        }
        day = end;
        if day <= root {
            record(day, &[]);
            continue;
        }
        out.clear();
        let mut work = Batch {
            today: day - 1,
            period: case.period,
            out,
        };
        root = if cursor.len != 0 {
            cursor.visit(&dates, &slots, &mut work)
        } else if plan == Groups {
            dir.sweep(&dates, Some(&mut work))
        } else {
            sweep(&mut proof, &dates, &bits, root, &mut work)
        };
        if cursor.len == 0 {
            out.sort_unstable();
        }
        record(day, out);
        // Only the last lap contains final successors. All occurrences
        // above, including the earlier laps, are still public to the sink.
        let skip = if cursor.len == 0 {
            0
        } else {
            out.len().saturating_sub(usize::from(cursor.len))
        };
        for &pair in &out[skip..] {
            let following = (pair >> 32) as u32 + case.period;
            if following >= day {
                dates[pair as u32 as usize] = following;
            }
        }
    }
    dates
}

fn check(case: &Case, plans: &[Plan], out: &mut Tape) -> usize {
    validate_horizon(case.days, case.period, case.jump);
    let mut oracle = case.start;
    let mut expected = Vec::new();
    for day in 0..case.days {
        if case.boundary(day) {
            case.open(day, &mut oracle);
        }
        for (i, date) in oracle.iter_mut().enumerate() {
            if *date == day {
                expected.push((u64::from(day) << 32) | i as u64);
                *date += case.period;
            }
        }
    }
    if case.days == 3650 {
        assert_eq!(expected.len(), 41610);
        assert!(!expected.contains(&(365u64 << 32))); // withdrawal wins the exact payday
        assert!(expected.contains(&((1095u64 << 32) | 1))); // separate hire
    }
    for &plan in plans {
        let mut k = 0;
        let end = run(case, plan, out, |end, actual| {
            assert_eq!(actual, &expected[k..k + actual.len()]);
            k += actual.len();
            assert!(k == 0 || expected[k - 1] >> 32 < u64::from(end));
            assert!(k == expected.len() || expected[k] >> 32 >= u64::from(end));
        });
        assert_eq!((k, end), (expected.len(), oracle));
    }
    expected.len()
}

fn main() {
    let bench = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [s] if s == "--bench" => true,
        [s] if s == "--close" => return close::check_and_time(),
        [s] if s == "--uniform" => return close::uniform::check_and_time(),
        _ => panic!("expected --bench, --close, --uniform or no arguments"),
    };
    let plans = [Flat, Equal, Groups, Mask, Columns, Adaptive, Cycle];
    let mut out = Vec::with_capacity(N);
    // Verify every cursor capacity, discontinuous live domains, all-day
    // ties and jumps crossing several wraps. Deliberate fallback at 81.
    assert_eq!(
        size_of::<Cursor>() + size_of::<u32>() + size_of::<[u16; 80]>(),
        168
    );
    for n in 0..=81 {
        let mut start = [EMPTY; N];
        for i in 0..n {
            start[i * 37 % N] = (i % 5) as u32;
        }
        let mut cursor = Cursor::default();
        cursor.build(&start, 5, &mut [0; 80]);
        assert_eq!(cursor.len as usize, if n <= 80 { n } else { 0 });
        check(
            &Case {
                name: "boundary",
                start,
                days: 35,
                jump: 13,
                period: 5,
            },
            &plans,
            &mut out,
        );
    }
    let mut cases = vec![];
    for (name, period, jump, days) in [
        ("ordered", 1280, 1, 64),
        ("permuted", 1280, 1, 64),
        ("payroll", 1, 1, 64),
        ("striped", 8, 1, 64),
        ("four-day", 4, 4, 64),
        ("overfull", 7, 28, 364),
        ("span", 7, 28, 364),
        ("quay-day", 7, 1, 3650),
        ("quay-jump", 7, 28, 3650),
    ] {
        let start = array::from_fn(|i| {
            let i = i as u32;
            match name {
                "ordered" => i,
                "permuted" => i * 37 % N as u32,
                "payroll" => 0,
                "striped" => i % 8,
                "four-day" if i % 16 == 0 => i / 16 % 4,
                "overfull" if i < 81 => i % 7,
                "span" if i < 80 => i % 8,
                _ if days == 3650 && i % 16 == 0 => (i / 16 + 1) % 7,
                _ => EMPTY,
            }
        });
        cases.push(Case {
            name,
            start,
            period,
            days,
            jump,
        });
    }
    println!(
        "case events / warm median us per complete trace: flat equal groups mask columns adaptive cycle"
    );
    for case in &cases {
        if case.name == "span" {
            let mut cursor = Cursor::default();
            cursor.build(&case.start, case.period, &mut [0; 80]);
            assert_eq!(cursor.len, 0);
        }
        let n = check(case, &plans, &mut out);
        print!("{} {n}", case.name);
        if bench {
            let reps = if case.days == 3650 { 2 } else { 20 };
            let mut times = [[0u128; 21]; 7];
            for r in 0..21 {
                for k in 0..7 {
                    let j = (r + k) % 7;
                    let start = Instant::now();
                    for _ in 0..reps {
                        black_box(run(black_box(case), plans[j], &mut out, |_, tape| {
                            black_box(tape);
                        }));
                    }
                    times[j][r] = start.elapsed().as_nanos() / reps;
                }
            }
            for mut values in times {
                values.sort_unstable();
                print!(" {:.3}", values[10] as f64 / 1000.0);
            }
        }
        println!();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLANS: [Plan; 7] = [Flat, Equal, Groups, Mask, Adaptive, Columns, Cycle];

    fn example() -> Case {
        let mut start = [EMPTY; N];
        start[0] = 1;
        Case {
            name: "limit",
            period: EMPTY - 1,
            days: 3,
            jump: 1,
            start,
        }
    }

    #[test]
    #[should_panic(expected = "unsupported date horizon")]
    fn refuse_sentinel_alias_before_the_oracle() {
        check(&example(), &PLANS, &mut Tape::with_capacity(N));
    }

    #[test]
    #[should_panic(expected = "unsupported date horizon")]
    fn refuse_sentinel_alias_before_the_first_cut() {
        run(&example(), Cycle, &mut Tape::with_capacity(N), |_, _| {
            panic!("published")
        });
    }

    #[test]
    fn final_live_successor_and_large_jump() {
        let mut case = example();
        case.period = EMPTY - 4;
        case.jump = u32::MAX;
        case.start[0] = 2;
        let mut tape = Tape::with_capacity(N);
        assert_eq!(check(&case, &PLANS, &mut tape), 1);
        assert_eq!(cut(EMPTY - 3, EMPTY - 2, 6), EMPTY - 2);
        case.days = EMPTY - 2;
        case.period = 1;
        case.jump = EMPTY - 3;
        case.start[0] = case.days - 1;
        for plan in PLANS {
            let mut ends = vec![];
            let dates = run(&case, plan, &mut tape, |end, rows| {
                ends.push((end, rows.len()))
            });
            assert_eq!(ends, [(case.days - 1, 0), (case.days, 1)]);
            assert_eq!(dates[0], case.days);
        }
        // A jump that produces > 1,280 events (B05) must stream in bounded
        // chunks without panicking or growing out's capacity.
        let multi = Case {
            name: "multi-period-jump",
            period: 1,
            days: 10,
            jump: 10,
            start: [0; N],
        };
        assert_eq!(check(&multi, &PLANS, &mut tape), 10 * N);
        assert_eq!(tape.capacity(), N);
    }

    #[test]
    fn compact_hhtw_r16_exact_272b_and_136y_horizon_parity() {
        assert_eq!(size_of::<CompactHhTwR16>(), 272);
        // Verify exact 1-second resolution across [0..63] (incl. [32..63]), 30d, 365d, 10yr, and 136yr!
        let mut dates = [EMPTY; N];
        let schedule: [(usize, u32); 10] = [
            (0, 1),
            (1, 2),
            (2, 31),
            (3, 32),
            (4, 33),
            (5, 63),
            (6, 2_592_000),      // 30 days
            (7, 31_536_000),     // 365 days
            (8, 315_360_000),    // 10 years
            (9, u32::MAX - 10),  // ~136.19 years
        ];
        let mut wheel = CompactHhTwR16::new();
        let mut next = [TW_NONE; N];
        for &(slot, due) in &schedule {
            dates[slot] = due;
            wheel.insert(&mut next, slot as u16, due, 0);
        }
        let mut now = 0u32;
        let mut fired = Vec::new();
        while let Some((lvl, bkt, start)) = wheel.next_bucket(now) {
            now = start;
            let mut cur = wheel.take_bucket(lvl, bkt);
            if lvl > 0 {
                while cur != TW_NONE {
                    let nxt = next[cur as usize];
                    wheel.insert(&mut next, cur, dates[cur as usize], now);
                    cur = nxt;
                }
            } else {
                while cur != TW_NONE {
                    let nxt = next[cur as usize];
                    fired.push((now, cur as usize));
                    cur = nxt;
                }
            }
        }
        let expected: Vec<(u32, usize)> = schedule.iter().map(|&(s, d)| (d, s)).collect();
        assert_eq!(fired, expected, "CompactHhTwR16 must fire every 1s..136.19y deadline in exact order");
    }
}
