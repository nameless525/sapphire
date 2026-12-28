//! Read-only QRY1 probe on one immutable, prevalidated owner cut.
//! No heap, search continuation, cross-cut cache or authority to issue a trip.
//! The independent canonical bytes and graph/policy identity come from the
//! verified cook. Untrusted bytes must match them exactly before use.
#![no_std]
#![forbid(unsafe_code)]

pub type Identity = [u8; 80]; // graph root and six owner pins
pub type Label = (u64, u16, u16); // distance, hops, first forward edge
pub type Candidate = (Label, u64);
pub const UNREACHABLE: Label = (u64::MAX, 0, u16::MAX);
pub const MISSING: Candidate = (UNREACHABLE, u64::MAX);
const LEAF: u16 = 0x8000;
const PREFIX: u16 = 0x4000;

#[derive(Clone, Copy)]
pub struct Seller {
    pub owner: u64,
    pub node: u16,
    pub release: u64,
    pub stock: u64,
}

pub struct Cut<'a> {
    pub identity: &'a Identity,
    pub closed: &'a [u16],
    pub now: u64,
    pub dusk: u64,
    pub sellers: &'a [Seller], // complete validated population with unique owners
}

#[derive(Debug, PartialEq, Eq)]
pub struct Ranking(pub [Candidate; 4]);

impl Ranking {
    #[inline]
    pub fn empty() -> Self {
        Self([MISSING; 4])
    }

    #[inline]
    pub fn consider(&mut self, item: Candidate) {
        if item < self.0[3] {
            let mut i = 3;
            while i > 0 && item < self.0[i - 1] {
                self.0[i] = self.0[i - 1];
                i -= 1;
            }
            self.0[i] = item;
        }
    }
}

// All views have checked lengths and immutable backing. No alignment assumptions.
fn word(bytes: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([bytes[i], bytes[i + 1]])
}

fn block<'a>(bytes: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (a, b) = bytes.split_at_checked(len)?;
    *bytes = b;
    Some(a)
}

pub struct Catalog<'a> {
    identity: &'a Identity,
    gates: &'a [u8],
    leaves: &'a [u8],
    roots: &'a [u8],
    heads: &'a [u8],
    nodes: &'a [u8],
    edges: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct Route<'a> {
    pub label: Label,
    prefix: Option<u16>,
    tail: &'a [u8],
}

impl Route<'_> {
    pub fn path(&self) -> impl Iterator<Item = u16> + '_ {
        self.prefix
            .into_iter()
            .chain(self.tail.chunks_exact(2).map(|p| word(p, 0)))
    }
}

impl<'a> Catalog<'a> {
    pub fn restore(wire: &'a [u8], canonical: &[u8], pins: &Identity) -> Option<Self> {
        Self::read::<false>(wire, canonical, pins)
    }

    fn read<const TABLE: bool>(wire: &'a [u8], canonical: &[u8], pins: &Identity) -> Option<Self> {
        if wire.len() > 65536 || wire.len() % 64 != 0 || wire != canonical {
            return None;
        }
        let mut bytes = wire;
        let h = block(&mut bytes, 112)?;
        let magic = if TABLE { b"QRT1" } else { b"QRY1" };
        if &h[..4] != magic || &h[32..] != pins || pins[32..].chunks_exact(8).any(|q| q == [0; 8]) {
            return None;
        }
        let [g, r, n, l, w, p] = [4, 6, 8, 10, 12, 14].map(|i| usize::from(word(h, i)));
        if g > 8 || !(1..=256).contains(&r) || p > r || l == 0 {
            return None;
        }
        for i in 0..8 {
            let e = word(h, 16 + 2 * i);
            if (i < g && (e >= 16384 || (i > 0 && word(h, 14 + 2 * i) >= e)))
                || (i >= g && e != u16::MAX)
            {
                return None;
            }
        }
        let leaves = block(&mut bytes, 16 * l)?;
        let roots = block(&mut bytes, 4 * r)?;
        let heads = block(&mut bytes, 8 * p)?;
        if TABLE && n > r {
            return None;
        }
        let stride = if TABLE { 2 << g } else { 6 };
        let nodes = block(&mut bytes, stride * n)?;
        let edges = block(&mut bytes, 2 * w)?;
        if bytes.len() >= 64 || bytes.iter().any(|&b| b != 0) {
            return None;
        }
        let child = |v: u16, before: usize| {
            usize::from(v) < before || (v >= LEAF && usize::from(v ^ LEAF) < l)
        };
        for (i, root) in roots.chunks_exact(4).enumerate() {
            let (source, v) = (word(root, 0), word(root, 2));
            if source >= 4096
                || (i > 0 && word(roots, 4 * i - 4) >= source)
                || !(child(v, n) || usize::from(v ^ PREFIX) < p)
            {
                return None;
            }
        }
        for head in heads.chunks_exact(8) {
            if word(head, 4) >= 16384 || !child(word(head, 6), n) {
                return None;
            }
        }
        if TABLE {
            if nodes.chunks_exact(2).any(|q| !child(word(q, 0), 0)) {
                return None;
            }
        } else {
            for (i, q) in nodes.chunks_exact(6).enumerate() {
                let (test, on, off) = (word(q, 0), word(q, 2), word(q, 4));
                if !test.is_power_of_two()
                    || test >= 1 << g
                    || on == off
                    || !child(on, i)
                    || !child(off, i)
                {
                    return None;
                }
            }
        }
        let mut cursor = 0;
        for q in leaves.chunks_exact(16) {
            let cost = u64::from_le_bytes(q[..8].try_into().ok()?);
            let (hops, first, source) = (word(q, 8), word(q, 10), word(q, 14));
            if cursor != usize::from(word(q, 12)) || hops >= 4096 {
                return None;
            }
            let next = cursor + usize::from(hops);
            if next > w {
                return None;
            }
            if cost == u64::MAX {
                if (cost, hops, first) != UNREACHABLE || source != u16::MAX {
                    return None;
                }
            } else if source >= 4096
                || cost > u64::from(hops) * u64::from(u32::MAX)
                || (hops == 0 && (first != 0 || source != 0))
                || (hops > 0 && (source == 0 || first != word(edges, 2 * cursor)))
            {
                return None;
            }
            cursor = next;
        }
        if cursor != w || edges.chunks_exact(2).any(|q| word(q, 0) >= 16384) {
            return None;
        }
        Some(Self {
            identity: h[32..].try_into().ok()?,
            gates: &h[16..16 + 2 * g],
            leaves,
            roots,
            heads,
            nodes,
            edges,
        })
    }

    fn bind(&self, cut: &Cut<'_>) -> Option<u16> {
        if self.identity != cut.identity || cut.closed.len() > self.gates.len() / 2 {
            return None;
        }
        let mut mask = 0;
        for &e in cut.closed {
            let i = self.gates.chunks_exact(2).position(|q| word(q, 0) == e)?;
            if mask & (1 << i) != 0 {
                return None;
            }
            mask |= 1 << i;
        }
        Some(mask)
    }

    fn root(&self, source: u16, hint: usize) -> Option<u16> {
        let (mut lo, mut hi) = (0, self.roots.len() / 4);
        if hint < hi && word(self.roots, hint * 4) == source {
            return Some(word(self.roots, hint * 4 + 2));
        }
        // A dense run works even under an unrelated seller order. Compare
        // the source at the proposed slot before accepting it.
        let index = usize::from(source.wrapping_sub(word(self.roots, 0)));
        if index < hi && word(self.roots, index * 4) == source {
            return Some(word(self.roots, index * 4 + 2));
        }
        while lo < hi {
            let m = (lo + hi) / 2;
            match word(self.roots, m * 4).cmp(&source) {
                core::cmp::Ordering::Equal => return Some(word(self.roots, m * 4 + 2)),
                core::cmp::Ordering::Greater => hi = m,
                core::cmp::Ordering::Less => lo = m + 1,
            }
        }
        None
    }

    fn tail<const TABLE: bool>(&self, mut v: u16, mask: u16, closed: &[u16]) -> Option<Route<'a>> {
        if TABLE && v < PREFIX {
            let index = (usize::from(v) << (self.gates.len() / 2)) + usize::from(mask);
            v = word(self.nodes, 2 * index);
        }
        let mut tested = 0;
        while !TABLE && v < PREFIX {
            let i = usize::from(v) * 6;
            let test = word(self.nodes, i);
            if tested & test != 0 {
                return None;
            }
            tested |= test;
            v = word(self.nodes, i + if test & mask == 0 { 2 } else { 4 });
        }
        let start = 16 * usize::from(v ^ LEAF);
        let q = &self.leaves[start..start + 16];
        let label = (
            u64::from_le_bytes(q[..8].try_into().ok()?),
            word(q, 8),
            word(q, 10),
        );
        let lo = 2 * usize::from(word(q, 12));
        let tail = &self.edges[lo..lo + 2 * usize::from(label.1)];
        if tail.chunks_exact(2).any(|e| closed.contains(&word(e, 0))) {
            return None;
        }
        Some(Route {
            label,
            prefix: None,
            tail,
        })
    }

    fn probe<const TABLE: bool>(
        &self,
        v: u16,
        mask: u16,
        closed: &[u16],
        last: &mut Option<(u16, Route<'a>)>,
    ) -> Option<Route<'a>> {
        if !(PREFIX..LEAF).contains(&v) {
            return self.tail::<TABLE>(v, mask, closed);
        }
        let i = 8 * usize::from(v ^ PREFIX);
        let head = &self.heads[i..i + 8];
        let (first, next) = (word(head, 4), word(head, 6));
        // At most one shared suffix. Its lifetime ends with this ranking.
        let mut suffix = match *last {
            Some((id, path)) if id == next => path,
            _ => {
                let path = self.tail::<TABLE>(next, mask, closed)?;
                *last = Some((next, path));
                path
            }
        };
        if suffix.label == UNREACHABLE {
            return Some(suffix);
        }
        if closed.contains(&first) || suffix.label.1 == 4095 {
            return None;
        }
        let weight = u32::from_le_bytes(head[..4].try_into().ok()?);
        suffix.label = (
            suffix.label.0 + u64::from(weight),
            suffix.label.1 + 1,
            first,
        );
        suffix.prefix = Some(first);
        Some(suffix)
    }

    pub fn lookup(&self, cut: &Cut<'_>, source: u16) -> Option<Route<'a>> {
        self.probe::<false>(
            self.root(source, 0)?,
            self.bind(cut)?,
            cut.closed,
            &mut None,
        )
    }

    pub fn rank(&self, cut: &Cut<'_>) -> Option<Ranking> {
        self.evaluate::<false>(cut)
    }

    fn evaluate<const TABLE: bool>(&self, cut: &Cut<'_>) -> Option<Ranking> {
        let mask = self.bind(cut)?;
        if cut.sellers.len() > 256 {
            return None;
        }
        let mut last = None;
        let mut best = Ranking::empty();
        let remaining = cut.dusk.saturating_sub(cut.now);
        for (i, s) in cut.sellers.iter().enumerate() {
            let v = self.root(s.node, i)?;
            if s.stock != 0 && cut.now >= s.release {
                let label = self.probe::<TABLE>(v, mask, cut.closed, &mut last)?.label;
                if label.0 < remaining {
                    best.consider((label, s.owner));
                }
            }
        }
        Some(best)
    }
}

/// Benchmark-only QRT1 control. Share all guards, fixed prefixes and
/// witnesses. Use one dense table per distinct variable decision root.
#[cfg(dense_control)]
pub struct Table<'a>(Catalog<'a>);

#[cfg(dense_control)]
impl<'a> Table<'a> {
    pub fn restore(wire: &'a [u8], canonical: &[u8], pins: &Identity) -> Option<Self> {
        Catalog::read::<true>(wire, canonical, pins).map(Self)
    }

    pub fn lookup(&self, cut: &Cut<'_>, source: u16) -> Option<Route<'a>> {
        self.0.probe::<true>(
            self.0.root(source, 0)?,
            self.0.bind(cut)?,
            cut.closed,
            &mut None,
        )
    }

    pub fn rank(&self, cut: &Cut<'_>) -> Option<Ranking> {
        self.0.evaluate::<true>(cut)
    }
}
