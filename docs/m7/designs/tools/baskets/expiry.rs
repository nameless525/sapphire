//! Detached control for fixed unit offers, FIFO service and chronological
//! expiration. Replay ALL events from empty. Every capacity rejects the new
//! offer when full. No rerouting, identity-dependent work or owner mutations.
//! Run with --check (default) or --bench.
#![forbid(unsafe_code)]

mod expiry_bench;
mod expiry_checks;
mod expiry_word;

#[derive(Clone, Copy, Debug)]
enum Event {
    Offer,
    Serve,
    Expire(u32), // inclusive offer serial, nondecreasing and never future
}

/// One unit of stock changes for every k >= |threshold|. Positive on
/// admission, negative on service or expiry. (0, 0) means no store in
/// scope changed. The serial identifies the reference FIFO's item
/// (unbounded here, 64 in expiry_word). Smaller stores can serve different
/// items. Each expiration does identify the actual item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Change {
    serial: u32,
    threshold: i64,
}

#[derive(Debug, PartialEq, Eq)]
enum Fault {
    Workspace,
    Serial,
    Cutoff,
}

fn cutoff(previous: u32, offered: u32, x: u32) -> Result<u32, Fault> {
    if x < previous || x > offered {
        Err(Fault::Cutoff)
    } else {
        Ok(x)
    }
}

// Optional preflight for a fixed tape. The live unbounded IDs are
// retired+1..=offered. This finds the exact required number of slots.
fn peak(events: &[Event]) -> Result<u32, Fault> {
    let (mut offered, mut retired, mut through, mut bound) = (0u32, 0, 0, 0);
    for &event in events {
        match event {
            Event::Offer => offered = offered.checked_add(1).ok_or(Fault::Serial)?,
            Event::Serve => retired += u32::from(retired < offered),
            Event::Expire(x) => {
                through = cutoff(through, offered, x)?;
                retired = retired.max(x);
            }
        }
        bound = bound.max(offered - retired);
    }
    Ok(bound)
}

// Internally, bit i describes the difference between stocks at i+1 and i.
// An orphan is an occupied bit with no live offer bearing that label.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Word {
    occupied: u64,
    orphan: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Node {
    any: u64,    // child has at least one occupied bit
    full: u64,   // child has no vacancies
    orphan: u64, // child has at least one orphan
}

// A u32 serial takes at most six base-64 digits, including the leaf bit.
const LEVELS: usize = (u32::BITS as usize).div_ceil(6) - 1;

#[derive(Debug)]
struct Layout {
    slots: usize,
    words: usize,
    nodes: usize,
    base: [usize; LEVELS], // starts of summary levels, bottom up
    depth: usize,
}

impl Layout {
    fn new(peak: u32) -> Self {
        let slots = peak as usize;
        let words = slots.div_ceil(64);
        let mut base = [0; LEVELS];
        let (mut n, mut nodes, mut depth) = (words, 0, 0);
        while n > 1 {
            base[depth] = nodes;
            n = n.div_ceil(64);
            nodes += n;
            depth += 1;
        }
        Self {
            slots,
            words,
            nodes,
            base,
            depth,
        }
    }

    // Requested payload only, independent of header size and allocator.
    fn bytes(&self) -> u64 {
        use std::mem::size_of;
        self.slots as u64 * (2 * size_of::<u32>()) as u64
            + self.words as u64 * size_of::<Word>() as u64
            + self.nodes as u64 * size_of::<Node>() as u64
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Buffers {
    fifo: Vec<u32>,
    counts: Vec<u32>,
    words: Vec<Word>,
    nodes: Vec<Node>,
}

impl Buffers {
    fn reserve(peak: u32) -> Result<Self, Fault> {
        fn allocate<T: Default + Copy>(len: usize) -> Result<Vec<T>, Fault> {
            let mut v = Vec::new();
            v.try_reserve_exact(len).map_err(|_| Fault::Workspace)?;
            v.resize(len, T::default());
            Ok(v)
        }
        let l = Layout::new(peak);
        Ok(Self {
            fifo: allocate(l.slots)?,
            counts: allocate(l.slots)?,
            words: allocate(l.words)?,
            nodes: allocate(l.nodes)?,
        })
    }

    // Validate every slice before clearing anything. Old FIFO entries
    // cannot be read until overwritten. No allocations during replay.
    fn start(&mut self, peak: u32) -> Result<Carrier<'_>, Fault> {
        let l = Layout::new(peak);
        let fifo = self.fifo.get_mut(..l.slots).ok_or(Fault::Workspace)?;
        let counts = self.counts.get_mut(..l.slots).ok_or(Fault::Workspace)?;
        let words = self.words.get_mut(..l.words).ok_or(Fault::Workspace)?;
        let nodes = self.nodes.get_mut(..l.nodes).ok_or(Fault::Workspace)?;
        counts.fill(0);
        words.fill(Word::default());
        nodes.fill(Node::default());
        Ok(Carrier {
            fifo,
            counts,
            words,
            nodes,
            base: l.base,
            depth: l.depth,
            offered: 0,
            through: 0,
            live: 0,
            head: 0,
            vacancy_floor: 0,
        })
    }
}

#[derive(Debug)]
struct Carrier<'a> {
    fifo: &'a mut [u32], // immutable admission indices of the live suffix
    counts: &'a mut [u32],
    words: &'a mut [Word],
    nodes: &'a mut [Node],
    base: [usize; LEVELS],
    depth: usize,
    offered: u32,
    through: u32,
    live: u32,
    head: usize,
    vacancy_floor: usize, // every earlier word is full
}

impl Carrier<'_> {
    // Rare stock query. Replaying thresholds answers activity questions
    // without counting any prefixes.
    fn stock(&self, k: u32) -> u32 {
        let n = (k as usize).min(self.fifo.len());
        let (whole, rest) = self.words.split_at(n / 64);
        let mut s = whole.iter().map(|w| w.occupied.count_ones()).sum::<u32>();
        if !n.is_multiple_of(64) {
            s += (rest[0].occupied & ((1 << (n % 64)) - 1)).count_ones();
        }
        s
    }

    // Requires at least one match. Padding stays zero. Before any admitted
    // offer, live < slots, so a real vacancy precedes every padding bit.
    #[inline]
    fn first(&self, vacancy: bool) -> usize {
        let select = |w: Word| if vacancy { !w.occupied } else { w.occupied };
        // Repeated fills and rolling expiry often stay in one word.
        let floor = if vacancy { self.vacancy_floor } else { 0 };
        let low = select(self.words[floor]);
        if low != 0 {
            return floor * 64 + low.trailing_zeros() as usize;
        }
        let mut child = 0;
        for &base in self.base[..self.depth].iter().rev() {
            let node = self.nodes[base + child];
            let bits = if vacancy { !node.full } else { node.any };
            debug_assert_ne!(bits, 0);
            child = child * 64 + bits.trailing_zeros() as usize;
        }
        let bits = select(self.words[child]);
        debug_assert_ne!(bits, 0);
        child * 64 + bits.trailing_zeros() as usize
    }

    // Each finite store is a suffix of the live FIFO filtered by admission
    // label. Its excess eligible count D is nonnegative and ends at zero.
    // The last nonzero difference of D must be -1, at the last orphan H.
    // At H-1 the oldest is missing, and queues are nested. At k >= H all
    // eligible items survive. Thus the oldest disappears at max(label,H).
    #[inline]
    fn expiry_index(&self, label: usize) -> usize {
        let mut child = 0;
        for &base in self.base[..self.depth].iter().rev() {
            let bits = self.nodes[base + child].orphan;
            if bits == 0 {
                return label;
            }
            child = child * 64 + (63 - bits.leading_zeros()) as usize;
        }
        let bits = self.words[child].orphan;
        if bits == 0 {
            return label;
        }
        label.max(child * 64 + (63 - bits.leading_zeros()) as usize)
    }

    // Propagate only transitions between empty/nonempty, full/nonfull,
    // or absent/present orphan sets. No scans through dense or empty runs.
    #[inline]
    fn refresh(&mut self, mut child: usize, before: Word) {
        let after = self.words[child];
        let mut any = (before.occupied == 0) != (after.occupied == 0);
        let mut full = (before.occupied == u64::MAX) != (after.occupied == u64::MAX);
        let mut orphan = (before.orphan == 0) != (after.orphan == 0);
        for &base in &self.base[..self.depth] {
            if !(any | full | orphan) {
                break;
            }
            let shift = child % 64;
            child /= 64;
            let n = &mut self.nodes[base + child];
            let old = *n;
            n.any ^= u64::from(any) << shift;
            n.full ^= u64::from(full) << shift;
            n.orphan ^= u64::from(orphan) << shift;
            any = (old.any == 0) != (n.any == 0);
            full = (old.full == u64::MAX) != (n.full == u64::MAX);
            orphan = (old.orphan == 0) != (n.orphan == 0);
        }
    }

    #[inline]
    fn remove(&mut self, expired: bool) -> Change {
        let a = self.fifo[self.head] as usize;
        let j = if expired {
            self.expiry_index(a)
        } else {
            self.first(false)
        };
        let i = j / 64;
        self.vacancy_floor = self.vacancy_floor.min(i);
        let mask = 1 << (j % 64);
        let before = self.words[i];
        debug_assert_ne!(before.occupied & mask, 0);
        self.words[i].occupied &= !mask;
        self.words[i].orphan &= !mask;
        self.counts[a] -= 1;
        if self.counts[a] == 0 && a != j {
            // Only the original label can become a new orphan. If the
            // indices share a word, propagate their net change once.
            let h = a / 64;
            let old = self.words[h];
            self.words[h].orphan |= old.occupied & (1 << (a % 64));
            if h != i {
                self.refresh(h, old);
            }
        }
        self.refresh(i, before);
        self.head += 1;
        if self.head == self.fifo.len() {
            self.head = 0;
        }
        self.live -= 1;
        Change {
            serial: self.offered - self.live,
            threshold: -(j as i64 + 1),
        }
    }

    /// Stream output in action order. No output for an already consumed
    /// serial on expiration. All returned faults precede mutation and emit.
    #[inline]
    fn step(&mut self, event: Event, mut emit: impl FnMut(Change)) -> Result<(), Fault> {
        match event {
            Event::Offer => {
                let serial = self.offered.checked_add(1).ok_or(Fault::Serial)?;
                let live = self.live as usize;
                if live == self.fifo.len() {
                    return Err(Fault::Workspace);
                }
                // At most live occupied bits, so j <= live. The ring and
                // histogram can both be sized to peak unbounded stock.
                let j = self.first(true);
                debug_assert!(j <= live);
                let i = j / 64;
                self.vacancy_floor = i;
                let before = self.words[i];
                self.words[i].occupied |= 1 << (j % 64);
                self.refresh(i, before);
                self.counts[j] += 1;
                let mut tail = self.head + live;
                if tail >= self.fifo.len() {
                    tail -= self.fifo.len();
                }
                self.fifo[tail] = j as u32;
                self.offered = serial;
                self.live += 1;
                emit(Change {
                    serial,
                    threshold: j as i64 + 1,
                });
            }
            Event::Serve if self.live == 0 => emit(Change::default()),
            Event::Serve => emit(self.remove(false)),
            Event::Expire(x) => {
                self.through = cutoff(self.through, self.offered, x)?;
                let removed = self.offered - self.live;
                for _ in 0..x.saturating_sub(removed) {
                    emit(self.remove(true));
                }
            }
        }
        Ok(())
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let arg = args.next();
    match (arg.as_deref().map(|a| a.to_str()), args.next()) {
        (None | Some(Some("--check")), None) => expiry_checks::check(),
        (Some(Some("--bench")), None) => expiry_bench::bench(),
        _ => {
            eprintln!("usage: expiry [--check|--bench]");
            std::process::exit(2);
        }
    }
}
