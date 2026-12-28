//! Optional private scratch for repeatedly edited groups. Internal nodes keep
//! pending maps. Opening an edit path pushes at most five parent transforms
//! into their children, then materializes at most one 32-member leaf.
use crate::group::{mask, Error, Event, Group, Map, Recipe, LIMIT};
use crate::life_time::{self, Band, Needs, FULL};

const BLOCK: usize = 32;
const LEAVES: usize = LIMIT / BLOCK;
const FIRST: usize = LEAVES - 1;

#[cfg(target_pointer_width = "64")]
const _: () = {
    use core::mem::size_of;
    assert!(size_of::<Node>() == 46);
    assert!(size_of::<Index<'_>>() == 3064);
    assert!(size_of::<Forecast<'_, '_>>() == 136);
    assert!(size_of::<Refinement>() == 6);
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Node {
    map: Map,
    live: u16,
    shared: bool,
}

impl Node {
    const EMPTY: Self = Self {
        map: Map {
            lo: [FULL; 7],
            hi: [0; 7],
            pivot: [0; 7],
        },
        live: 0,
        shared: true,
    };

    fn absorb(&mut self, lo: Needs, hi: Needs, count: u16, shared: bool) {
        if count == 0 {
            return;
        }
        self.shared &= shared;
        for i in 0..7 {
            if self.live != 0 && self.map.lo[i] as u8 != lo[i] as u8 {
                self.shared = false;
            }
            self.map.lo[i] = self.map.lo[i].min(lo[i]);
            self.map.hi[i] = self.map.hi[i].max(hi[i]);
        }
        self.map.pivot = self.map.lo;
        self.live += count;
    }

    fn push(&mut self, parent: Self) {
        if self.live != 0 {
            self.map = self.map.then(parent.map);
            // This proof need only be sufficient. An unknown result in shared
            // mode triggers a full readback before forecasting.
            self.shared = parent.shared || self.map.lo == self.map.hi;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Refinement {
    pub nodes: u16,
    pub rows: u16,
    pub ties: u16,
}

/// A borrowed scratch directory. Its backing alone does not represent the
/// advanced values. Read through needs(), or materialize before releasing it.
pub struct Index<'a> {
    rows: &'a mut [Needs],
    live: [u32; LEAVES],
    tree: [Node; LEAVES * 2 - 1],
    at: u64,
    revision: u64,
}

impl<'a> Index<'a> {
    pub fn new(at: u64, revision: u64, rows: &'a mut [Needs]) -> Result<Self, Error> {
        if rows.is_empty() {
            return Err(Error::Empty);
        }
        if rows.len() > LIMIT {
            return Err(Error::OverLimit);
        }
        if rows.iter().flatten().any(|&x| x > FULL) {
            return Err(life_time::Error::BadNeed.into());
        }
        let mut out = Self {
            rows,
            at,
            revision,
            live: [0; LEAVES],
            tree: [Node::EMPTY; LEAVES * 2 - 1],
        };
        for i in 0..out.rows.len() {
            out.live[i / BLOCK] |= 1 << (i % BLOCK);
        }
        for i in 0..LEAVES {
            out.leaf(i);
        }
        for i in (0..FIRST).rev() {
            out.merge(i);
        }
        Ok(out)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn at(&self) -> u64 {
        self.at
    }
    pub fn count(&self) -> usize {
        usize::from(self.tree[0].live)
    }

    fn leaf(&mut self, b: usize) {
        let mut n = Node::EMPTY;
        let mut bits = self.live[b];
        while bits != 0 {
            let q = self.rows[b * BLOCK + bits.trailing_zeros() as usize];
            n.absorb(q, q, 1, true);
            bits &= bits - 1;
        }
        self.tree[FIRST + b] = n;
    }

    fn merge(&mut self, i: usize) {
        let mut n = Node::EMPTY;
        for child in [self.tree[2 * i + 1], self.tree[2 * i + 2]] {
            n.absorb(child.map.lo, child.map.hi, child.live, child.shared);
        }
        self.tree[i] = n;
    }

    fn enabled(&self, slot: usize) -> bool {
        slot < self.rows.len() && self.live[slot / BLOCK] & (1 << (slot % BLOCK)) != 0
    }

    pub fn rank(&self, slot: usize) -> Option<usize> {
        if !self.enabled(slot) {
            return None;
        }
        let mask = (1u32 << (slot % BLOCK)) - 1;
        let mut k = (self.live[slot / BLOCK] & mask).count_ones() as usize;
        let mut i = FIRST + slot / BLOCK;
        while i > 0 {
            if i % 2 == 0 {
                k += usize::from(self.tree[i - 1].live);
            }
            i = (i - 1) / 2;
        }
        Some(k)
    }

    pub fn select(&self, mut k: usize) -> Option<usize> {
        if k >= self.count() {
            return None;
        }
        let mut i = 0;
        while i < FIRST {
            i = i * 2 + 1;
            let left = usize::from(self.tree[i].live);
            if k >= left {
                k -= left;
                i += 1;
            }
        }
        let b = i - FIRST;
        let mut bits = self.live[b];
        for _ in 0..k {
            bits &= bits - 1;
        }
        Some(b * BLOCK + bits.trailing_zeros() as usize)
    }

    fn read(&self, root: Map, slot: usize) -> Option<Needs> {
        if !self.enabled(slot) {
            return None;
        }
        let mut q = self.rows[slot];
        let mut i = FIRST + slot / BLOCK;
        while i != 0 {
            q = self.tree[i].map.apply(q);
            i = (i - 1) / 2;
        }
        Some(root.apply(q))
    }

    pub fn needs(&self, slot: usize) -> Option<Needs> {
        self.read(self.tree[0].map, slot)
    }

    fn check(&self, expected: u64) -> Result<(), Error> {
        if expected != self.revision {
            return Err(Error::StaleRevision);
        }
        if expected == u64::MAX {
            return Err(Error::RevisionExhausted);
        }
        Ok(())
    }

    /// Replace, enable or mask a slot at this cut. All fallible checks precede
    /// any push. Even a byte-identical rewrite consumes a revision.
    pub fn replace(&mut self, expected: u64, slot: usize, q: Option<Needs>) -> Result<(), Error> {
        self.check(expected)?;
        if slot >= self.rows.len() {
            return Err(Error::BadRange);
        }
        if q.is_some_and(|a| a.iter().any(|&x| x > FULL)) {
            return Err(life_time::Error::BadNeed.into());
        }
        let b = slot / BLOCK;
        let mut i = 0;
        for bit in (0..LEAVES.ilog2()).rev() {
            let parent = self.tree[i];
            i = 2 * i + 1;
            self.tree[i].push(parent);
            self.tree[i + 1].push(parent);
            i += (b >> bit) & 1;
        }
        let mut bits = self.live[b];
        while bits != 0 {
            let j = b * BLOCK + bits.trailing_zeros() as usize;
            self.rows[j] = self.tree[i].map.apply(self.rows[j]);
            bits &= bits - 1;
        }
        let bit = 1 << (slot % BLOCK);
        if let Some(value) = q {
            self.rows[slot] = value;
            self.live[b] |= bit;
        } else {
            self.live[b] &= !bit;
        }
        self.leaf(b);
        while i > 0 {
            i = (i - 1) / 2;
            self.merge(i);
        }
        self.revision += 1;
        Ok(())
    }

    /// Pin the local state until the forecast is either dropped or advanced.
    /// The caller must still pin all external inputs and reject revoked cuts.
    pub fn forecast(
        &mut self,
        expected: u64,
        recipe: &Recipe<'_>,
        origin: u64,
        through: u64,
        shared: bool,
    ) -> Result<Forecast<'_, 'a>, Error> {
        self.check(expected)?;
        let mut root = self.tree[0];
        if root.live == 0 {
            return Err(Error::Empty);
        }
        let mut checked = 0;
        if shared && !root.shared {
            let r = root.map.lo.map(|x| x as u8);
            for slot in 0..self.rows.len() {
                checked += 1;
                if self.needs(slot).is_some_and(|q| q.map(|x| x as u8) != r) {
                    return Err(Error::UnsharedOpening);
                }
            }
        }
        let supports = [root.map.lo, root.map.hi];
        let g = Group::new(self.at, &supports)?;
        let (projected, mut event) = if shared {
            g.project_shared(recipe, origin, through)?
        } else {
            g.project(recipe, origin, through)?
        };
        event.work.residual_rows += checked;
        root.map = root.map.then(projected.map());
        root.shared = if shared {
            event.split == 0
        } else {
            root.map.lo == root.map.hi || (root.shared && projected.certified())
        };
        Ok(Forecast {
            owner: self,
            root,
            event,
            bands: recipe.bands,
        })
    }

    /// Consume all pending transforms. Masked entries are left unspecified.
    pub fn materialize(self) -> (&'a mut [Needs], [u32; LEAVES]) {
        for i in 0..self.rows.len() {
            if let Some(q) = self.needs(i) {
                self.rows[i] = q;
            }
        }
        (self.rows, self.live)
    }
}

/// Private prediction. Dropping it leaves the index untouched. Advancing it
/// changes only the scratch directory, never the authoritative calendar.
pub struct Forecast<'i, 'a> {
    owner: &'i mut Index<'a>,
    root: Node,
    event: Event,
    bands: [Band; 7],
}

impl Forecast<'_, '_> {
    pub fn event(&self) -> Event {
        self.event
    }
    pub fn needs(&self, slot: usize) -> Option<Needs> {
        self.owner.read(self.root.map, slot)
    }

    /// Visit exact ties in increasing raw slot order without allocating a list.
    pub fn ties(&self, mut emit: impl FnMut(usize, u8)) -> Refinement {
        let mut stats = Refinement::default();
        if self.event.hit != 0 {
            self.visit(0, self.root.map, &mut emit, &mut stats);
        }
        stats
    }

    fn visit(&self, i: usize, map: Map, emit: &mut impl FnMut(usize, u8), stats: &mut Refinement) {
        stats.nodes += 1;
        if mask(map.lo, &self.bands) | mask(map.hi, &self.bands) == 0 {
            return;
        }
        if i < FIRST {
            for j in [2 * i + 1, 2 * i + 2] {
                let child = self.owner.tree[j];
                if child.live > 0 {
                    self.visit(j, child.map.then(map), emit, stats);
                }
            }
        } else {
            let b = i - FIRST;
            let mut bits = self.owner.live[b];
            while bits != 0 {
                let j = b * BLOCK + bits.trailing_zeros() as usize;
                let m = mask(map.apply(self.owner.rows[j]), &self.bands);
                stats.rows += 1;
                if m != 0 {
                    emit(j, m);
                    stats.ties += 1;
                }
                bits &= bits - 1;
            }
        }
    }

    pub fn advance(self) -> Result<(), Error> {
        if self.event.split != 0 {
            return Err(Error::SplitRequired);
        }
        self.owner.tree[0] = self.root;
        self.owner.at = self.event.at;
        self.owner.revision += 1;
        Ok(())
    }
}
