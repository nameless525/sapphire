//! D44 / LC17. Offline evaluation of sets of possible second activities.
//! See menu.md for the protocol, cap accounting and cofactor proofs.
#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};
use std::mem::size_of;
use std::ops::Range;

mod menu_bench;
mod menu_checks;

type Result<T> = std::result::Result<T, &'static str>;

const INPUT: usize = 16 << 20;
const GATES: usize = 1 << 16;
const ARCS: usize = 1 << 20;
const MEMORY: &str = "allocation failed";

#[derive(Clone, Copy)]
struct Limits {
    cells: usize,
    calls: usize,
    decode: usize,
    output: usize,
}

const LIMITS: Limits = Limits {
    cells: 1 << 20,
    calls: 1 << 24,
    decode: 1 << 23,
    output: 1 << 22,
};

// Bounded request sizes. No dependence on Vec's geometric growth policy.
fn reserve<T>(v: &mut Vec<T>, extra: usize, limit: usize, err: &'static str) -> Result<()> {
    if extra > limit - v.len() {
        return Err(err);
    }
    if extra > v.capacity() - v.len() {
        let wanted = (v.len() + extra).next_power_of_two().min(limit);
        v.try_reserve_exact(wanted - v.len()).map_err(|_| MEMORY)?;
    }
    Ok(())
}

fn buffer<T>(n: usize) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| MEMORY)?;
    Ok(v)
}

fn bytes<T>(v: &Vec<T>) -> usize {
    v.capacity() * size_of::<T>()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Join {
    Pick,
    All,
}

impl Join {
    fn width(self, a: i32, b: i32) -> i32 {
        match self {
            Self::Pick => a.max(b),
            Self::All => a.min(b),
        }
    }
}

#[derive(Debug)]
enum Gate {
    Exit(u32),
    Closed,
    Fork(Join, Range<usize>),
}

struct Dag {
    bits: u32,
    gates: Vec<Gate>,
    arcs: Vec<u32>,
}

fn domain(bits: u32) -> u32 {
    u32::MAX >> (32 - bits)
}

fn decimal(s: Option<&str>) -> Result<u32> {
    let raw = s.ok_or("missing number")?;
    if !raw.bytes().all(|ch| ch.is_ascii_digit()) {
        return Err("expected unsigned decimal");
    }
    raw.parse().map_err(|_| "number out of range")
}

fn parse(text: &str) -> Result<Dag> {
    if text.len() > INPUT || !text.is_ascii() {
        return Err("input size or encoding");
    }
    let mut lines = text.lines();
    let mut header = lines
        .next()
        .ok_or("missing header")?
        .split_ascii_whitespace();
    if header.next() != Some("m7-menu") || header.next() != Some("1") {
        return Err("wrong format or version");
    }
    let bits = decimal(header.next())?;
    let n = decimal(header.next())? as usize;
    if !(1..=32).contains(&bits) || !(1..=GATES).contains(&n) || header.next().is_some() {
        return Err("invalid header");
    }
    let mut gates = buffer(n)?;
    let mut arcs = Vec::new();
    for i in 0..n {
        let mut fields = lines.next().ok_or("missing gate")?.split_ascii_whitespace();
        let gate = match fields.next() {
            Some("E") => {
                let mask = decimal(fields.next())?;
                if mask > domain(bits) {
                    return Err("unknown activity bit");
                }
                Gate::Exit(mask)
            }
            Some("X") => Gate::Closed,
            Some(op @ ("P" | "A")) => {
                let start = arcs.len();
                for token in fields.by_ref() {
                    let id = decimal(Some(token))?;
                    if id == 0 || id as usize > i {
                        return Err("expected earlier gate");
                    }
                    reserve(&mut arcs, 1, ARCS, "arc limit")?;
                    arcs.push(id - 1);
                }
                if start == arcs.len() {
                    return Err("empty fork");
                }
                let join = if op == "P" { Join::Pick } else { Join::All };
                Gate::Fork(join, start..arcs.len())
            }
            _ => return Err("unknown gate"),
        };
        if fields.next().is_some() {
            return Err("trailing field");
        }
        gates.push(gate);
    }
    if lines.next().is_some() {
        return Err("trailing line");
    }
    Ok(Dag { bits, gates, arcs })
}

#[derive(Debug, Clone, Copy, Default)]
struct Span {
    start: u32,
    len: u32,
}

impl Span {
    fn indices(self) -> Range<usize> {
        self.start as usize..(self.start + self.len) as usize
    }
}

#[derive(Debug, Clone, Copy)]
struct Row {
    span: Span,
    free: u32,
    adaptive: i32,
}

struct Report {
    rows: Vec<Row>,
    masks: Vec<u32>,
    emitted: usize,
}

impl Report {
    fn new(n: usize) -> Result<Self> {
        Ok(Self {
            rows: buffer(n)?,
            masks: Vec::new(),
            emitted: 0,
        })
    }

    fn push(&mut self, row: Row, limit: usize) -> Result<()> {
        self.emitted += row.span.len as usize;
        if self.emitted > limit {
            return Err("output limit");
        }
        self.rows.push(row);
        Ok(())
    }

    fn at(&self, i: usize) -> impl Iterator<Item = u32> + '_ {
        let row = self.rows[i];
        self.masks[row.span.indices()]
            .iter()
            .map(move |m| m | row.free)
    }

    fn bytes(&self) -> usize {
        bytes(&self.rows) + bytes(&self.masks)
    }

    fn write(&self, mut out: impl Write) -> io::Result<()> {
        for (i, row) in self.rows.iter().enumerate() {
            write!(out, "{} {} {}", i + 1, row.adaptive, row.span.len)?;
            for mask in self.at(i) {
                write!(out, " {mask}")?;
            }
            writeln!(out)?;
        }
        out.flush()
    }
}

// For any subset of the low six options, one bit for each of its submasks.
const fn submasks() -> [u64; 64] {
    let mut words = [1; 64];
    let mut i = 1usize;
    while i < 64 {
        let w = words[i & (i - 1)];
        words[i] = w | (w << (1 << i.trailing_zeros()));
        i += 1;
    }
    words
}

const DOWN: [u64; 64] = submasks();
const ABSENT: [u64; 6] = [DOWN[62], DOWN[61], DOWN[59], DOWN[55], DOWN[47], DOWN[31]];

fn maximal(down: u64) -> u64 {
    let mut covered = 0;
    for (i, absent) in ABSENT.iter().enumerate() {
        covered |= (down >> (1 << i)) & absent;
    }
    down & !covered
}

fn append_word(out: &mut Vec<u32>, mut word: u64, base: u32) {
    while word != 0 {
        out.push(base | word.trailing_zeros());
        word &= word - 1;
    }
}

// Value = core times the full powerset of the free axes. Disjoint supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Edge {
    id: u32,
    free: u32,
}

const DEAD: Edge = Edge { id: 0, free: 0 };

impl Edge {
    fn cube(free: u32) -> Self {
        Self { id: 1, free }
    }

    fn lift(self, more: u32) -> Self {
        Self {
            free: self.free | more,
            ..self
        }
    }

    fn key(self) -> u64 {
        (u64::from(self.free) << 32) | u64::from(self.id)
    }
}

// Direct-mapped caches. The index only predicts a location. Every hit
// compares the entire key, every eviction is safe, misses consume budget.
fn index(key: u64, len: usize) -> usize {
    let x = (key ^ (key >> 29)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((x ^ (x >> 32)) as usize) & (len - 1)
}

fn pair(a: Edge, b: Edge) -> u64 {
    a.key().wrapping_mul(0xd6e8_feb8_6659_fd93) ^ b.key().rotate_left(21)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Word(u64),
    Cut(u32, Edge, Edge),
}

impl Kind {
    fn key(self) -> u64 {
        match self {
            Self::Word(w) => w,
            Self::Cut(bit, lo, hi) => pair(lo, hi) ^ u64::from(bit),
        }
    }
}

struct Cell {
    kind: Kind,
    support: u32,
    span: Span,
}

#[derive(Clone, Copy)]
struct Entry {
    op: Join,
    a: Edge,
    b: Edge,
    result: Edge,
}

#[derive(Default, Debug)]
struct Metrics {
    calls: usize,
    hits: usize,
    cells: usize,
    decode: usize,
    bytes: usize,
}

// charge() already reserved the full cost of both child spans.
fn append_lifted(pool: &mut Vec<u32>, span: Span, free: u32) {
    let start = pool.len();
    debug_assert!(start + span.len as usize <= pool.capacity());
    pool.resize(start + span.len as usize, 0);
    let (prior, output) = pool.split_at_mut(start);
    for (dst, &src) in output.iter_mut().zip(&prior[span.indices()]) {
        *dst = src | free;
    }
}

struct Diagram {
    cells: Vec<Cell>,
    names: Vec<u32>,
    cache: Vec<Entry>,
    limits: Limits,
    work: Metrics,
}

impl Diagram {
    fn new(slots: usize, limits: Limits) -> Result<Self> {
        let mut cells = buffer(2)?;
        for word in 0..=1 {
            cells.push(Cell {
                kind: Kind::Word(word),
                support: 0,
                span: Span::default(),
            });
        }
        let mut names = buffer(slots)?;
        names.resize(slots, 0);
        let mut cache = buffer(slots)?;
        cache.resize(
            slots,
            Entry {
                op: Join::Pick,
                a: DEAD,
                b: DEAD,
                result: DEAD,
            },
        );
        Ok(Self {
            cells,
            names,
            cache,
            limits,
            work: Metrics::default(),
        })
    }

    fn support(&self, edge: Edge) -> u32 {
        self.cells[edge.id as usize].support | edge.free
    }

    fn intern(&mut self, kind: Kind, support: u32, free: u32) -> Result<Edge> {
        let i = index(kind.key(), self.names.len());
        let old = self.names[i];
        if self.cells[old as usize].kind == kind {
            return Ok(Edge { id: old, free });
        }
        reserve(&mut self.cells, 1, self.limits.cells, "cell limit")?;
        let id = self.cells.len() as u32;
        self.cells.push(Cell {
            kind,
            support,
            span: Span::default(),
        });
        self.names[i] = id;
        Ok(Edge { id, free })
    }

    fn factor_word(&mut self, word: u64) -> Result<Edge> {
        if word == 0 {
            return Ok(DEAD);
        }
        let maxima = maximal(word);
        let (mut support, mut free) = (0, 0);
        for (i, absent) in ABSENT.iter().enumerate() {
            if maxima & absent == 0 {
                free |= 1 << i;
            } else if maxima & !absent != 0 {
                support |= 1 << i;
            }
        }
        if support == 0 {
            return Ok(Edge::cube(free));
        }
        self.intern(Kind::Word(word & DOWN[63 - free as usize]), support, free)
    }

    fn word(&self, edge: Edge) -> u64 {
        let Kind::Word(w) = self.cells[edge.id as usize].kind else {
            unreachable!()
        };
        // Disjoint axes make the term exponents add without bit overlap.
        // Every product term is unique and the highest position is at most 63.
        w * DOWN[edge.free as usize]
    }

    fn split(&self, edge: Edge, bit: u32) -> (Edge, Edge) {
        if edge.free & bit != 0 {
            let rest = Edge {
                free: edge.free ^ bit,
                ..edge
            };
            return (rest, rest);
        }
        if let Kind::Cut(at, lo, hi) = self.cells[edge.id as usize].kind {
            if bit == at {
                return (lo.lift(edge.free), hi.lift(edge.free));
            }
        }
        (edge, DEAD)
    }

    fn cut(&mut self, bit: u32, mut lo: Edge, mut hi: Edge) -> Result<Edge> {
        if hi == DEAD {
            return Ok(lo);
        }
        if lo == hi {
            return Ok(lo.lift(bit));
        }
        let free = lo.free & hi.free;
        lo.free ^= free;
        hi.free ^= free;
        // Both cofactors are downsets and high is contained in low.
        self.intern(Kind::Cut(bit, lo, hi), self.support(lo) | bit, free)
    }

    fn apply<const FACTOR: bool>(&mut self, op: Join, mut a: Edge, mut b: Edge) -> Result<Edge> {
        self.work.calls += 1;
        if self.work.calls > self.limits.calls {
            return Err("apply limit");
        }
        if a == DEAD || b == DEAD {
            return Ok(match op {
                Join::All => DEAD,
                Join::Pick if a == DEAD => b,
                Join::Pick => a,
            });
        }
        if a.id == b.id {
            if op == Join::All {
                return Ok(Edge {
                    id: a.id,
                    free: a.free & b.free,
                });
            }
            if a.free & !b.free == 0 {
                return Ok(b);
            }
            if b.free & !a.free == 0 {
                return Ok(a);
            }
        }
        let sa = self.support(a);
        let sb = self.support(b);
        if sa & !b.free == 0 {
            return Ok(if op == Join::Pick { b } else { a });
        }
        if sb & !a.free == 0 {
            return Ok(if op == Join::Pick { a } else { b });
        }
        if op == Join::All {
            if sa & sb == 0 {
                return Ok(Edge::cube(0));
            }
            a.free &= sb;
            b.free &= sa;
        }
        // Reuse even across subgames with different independent options.
        let common = if FACTOR { a.free & b.free } else { 0 };
        a.free ^= common;
        b.free ^= common;
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        let slot = index(pair(a, b) ^ op as u64, self.cache.len());
        let hit = self.cache[slot];
        if hit.a == a && hit.b == b && hit.op == op {
            self.work.hits += 1;
            return Ok(hit.result.lift(common));
        }
        let support = self.support(a) | self.support(b);
        let result = if support < 64 {
            let (x, y) = (self.word(a), self.word(b));
            self.factor_word(if op == Join::Pick { x | y } else { x & y })?
        } else {
            let bit = 1 << (31 - support.leading_zeros());
            let (a0, a1) = self.split(a, bit);
            let (b0, b1) = self.split(b, bit);
            let lo = self.apply::<FACTOR>(op, a0, b0)?;
            let hi = self.apply::<FACTOR>(op, a1, b1)?;
            self.cut(bit, lo, hi)?
        };
        self.cache[slot] = Entry { op, a, b, result };
        Ok(result.lift(common))
    }

    fn charge(&mut self, pool: &mut Vec<u32>, n: u32) -> Result<()> {
        self.work.decode += n as usize;
        if self.work.decode > self.limits.decode {
            return Err("decode limit");
        }
        reserve(pool, n as usize, self.limits.decode, "decode limit")
    }

    fn maxima(&mut self, id: u32, pool: &mut Vec<u32>) -> Result<Span> {
        let cell = &self.cells[id as usize];
        if id == 0 || cell.span.len != 0 {
            return Ok(cell.span);
        }
        let start;
        match cell.kind {
            Kind::Word(word) => {
                let masks = maximal(word);
                self.charge(pool, masks.count_ones())?;
                start = pool.len();
                append_word(pool, masks, 0);
            }
            Kind::Cut(bit, lo, hi) => {
                let left = self.maxima(lo.id, pool)?;
                let right = self.maxima(hi.id, pool)?;
                self.charge(pool, left.len + right.len)?;
                start = pool.len();
                // A maximal low mask covered from high must be *equal* to
                // some maximal high mask. Cancel in one ascending merge.
                if lo.free & !self.support(hi) != 0 {
                    // Every low maximum has a bit absent from all high
                    // requests. Both sorted spans survive in full.
                    append_lifted(pool, left, lo.free);
                } else {
                    let mut j = right.start as usize;
                    let end = right.indices().end;
                    for i in left.indices() {
                        let m = pool[i] | lo.free;
                        while j < end && (pool[j] | hi.free) < m {
                            j += 1;
                        }
                        if j == end || (pool[j] | hi.free) != m {
                            pool.push(m);
                        }
                    }
                }
                append_lifted(pool, right, hi.free | bit);
            }
        }
        let span = Span {
            start: start as u32,
            len: (pool.len() - start) as u32,
        };
        self.cells[id as usize].span = span;
        Ok(span)
    }
}

fn slots(dag: &Dag) -> usize {
    (2 * dag.arcs.len()).next_power_of_two().clamp(64, 1 << 18)
}

fn solve<const FACTOR: bool>(dag: &Dag, limits: Limits, slots: usize) -> Result<(Report, Metrics)> {
    let mut d = Diagram::new(slots, limits)?;
    let mut roots: Vec<Edge> = buffer(dag.gates.len())?;
    let mut report = Report::new(dag.gates.len())?;
    for gate in &dag.gates {
        let (edge, adaptive) = match *gate {
            Gate::Exit(m) => (Edge::cube(m), m.count_ones() as i32),
            Gate::Closed => (DEAD, -1),
            Gate::Fork(op, ref range) => {
                let ids = &dag.arcs[range.clone()];
                let first = ids[0] as usize;
                let mut edge = roots[first];
                let mut w = report.rows[first].adaptive;
                for &id in &ids[1..] {
                    w = op.width(w, report.rows[id as usize].adaptive);
                    edge = d.apply::<FACTOR>(op, edge, roots[id as usize])?;
                }
                (edge, w)
            }
        };
        let span = d.maxima(edge.id, &mut report.masks)?;
        report.push(
            Row {
                span,
                free: edge.free,
                adaptive,
            },
            limits.output,
        )?;
        roots.push(edge);
    }
    d.work.cells = d.cells.len();
    d.work.bytes =
        report.bytes() + bytes(&roots) + bytes(&d.cells) + bytes(&d.names) + bytes(&d.cache);
    Ok((report, d.work))
}

// Up to six activities the complete family fits in one terminal. There
// is no split or cross-product, so bypass both caches and the cell pool.
fn one_word(dag: &Dag) -> Result<(Report, Metrics)> {
    let mut values: Vec<u64> = buffer(dag.gates.len())?;
    let mut report = Report::new(dag.gates.len())?;
    for gate in &dag.gates {
        let (word, adaptive) = match *gate {
            Gate::Closed => (0, -1),
            Gate::Exit(mask) => (DOWN[mask as usize], mask.count_ones() as i32),
            Gate::Fork(op, ref range) => {
                let ids = &dag.arcs[range.clone()];
                let first = ids[0] as usize;
                let mut word = values[first];
                let mut w = report.rows[first].adaptive;
                for &child in &ids[1..] {
                    let i = child as usize;
                    w = op.width(w, report.rows[i].adaptive);
                    match op {
                        Join::Pick => word |= values[i],
                        Join::All => word &= values[i],
                    }
                }
                (word, w)
            }
        };
        let masks = maximal(word);
        let span = Span {
            start: report.masks.len() as u32,
            len: masks.count_ones(),
        };
        reserve(
            &mut report.masks,
            span.len as usize,
            LIMITS.output,
            "output limit",
        )?;
        append_word(&mut report.masks, masks, 0);
        report.push(
            Row {
                span,
                free: 0,
                adaptive,
            },
            LIMITS.output,
        )?;
        values.push(word);
    }
    let work = Metrics {
        calls: dag.arcs.len(),
        cells: values.len(),
        bytes: report.bytes() + bytes(&values),
        ..Metrics::default()
    };
    Ok((report, work))
}

fn diagram(dag: &Dag) -> Result<(Report, Metrics)> {
    solve::<true>(dag, LIMITS, slots(dag))
}

// Keep a bounded antichain directly. If an intermediate frontier or
// the work exceeds the trial budget, drop the trial and use the diagram.
const FRONTIER: usize = 32;

const NEIGHBORS: [u64; 64] = {
    let mut out = [0; 64];
    let mut i = 0;
    while i < 64 {
        let mut bit = 1;
        while bit < 64 {
            if bit & i == 0 {
                out[i] |= 1 << (bit | i);
            }
            bit <<= 1;
        }
        i += 1;
    }
    out
};

// A child has a nonempty high block exactly when low zero is present.
// This makes the intersection of live block masks exact.
// Build only this intersection. Use the powerset word for the low six
// positions and enumerate high submasks. No per-gate bitmap storage.
fn local_all(
    report: &Report,
    ids: &[u32],
    bits: u32,
    out: &mut [u32; FRONTIER],
    budget: &mut usize,
) -> Option<(i32, usize)> {
    let n = 1usize << (bits - 6);
    let mut a = [u64::MAX; 64];
    let mut b = [0u64; 64];
    let mut w = 32;
    let mut active = u64::MAX;
    for &id in ids {
        let row = report.rows[id as usize];
        if row.adaptive == -1 {
            return Some((-1, 0));
        }
        w = w.min(row.adaptive);
        let mut live = 0;
        *budget = budget.checked_sub(row.span.len as usize)?;
        b[..n].fill(0);
        for &m in &report.masks[row.span.indices()] {
            let key = m as usize >> 6;
            let low = DOWN[m as usize & 63];
            live |= DOWN[key];
            let mut h = key;
            loop {
                b[h] |= low;
                if h == 0 {
                    break;
                }
                h = (h - 1) & key;
            }
        }
        active &= live;
        for i in 0..n {
            a[i] &= b[i];
        }
    }
    // Non-maximal requests have an immediate extension. Check local
    // extensions with shifts and high extensions in later active blocks.
    let mut len = 0;
    while active != 0 {
        let i = active.trailing_zeros() as usize;
        active &= active - 1;
        let mut top = maximal(a[i]);
        let mut higher = NEIGHBORS[i] & active;
        while higher != 0 && top != 0 {
            top &= !a[higher.trailing_zeros() as usize];
            higher &= higher - 1;
        }
        while top != 0 {
            *out.get_mut(len)? = (i as u32) << 6 | top.trailing_zeros();
            len += 1;
            top &= top - 1;
        }
    }
    Some((w, len))
}

// For union it suffices to retain maximal names after each insertion.
fn stream_pick(
    report: &Report,
    ids: &[u32],
    out: &mut [u32; FRONTIER],
    budget: &mut usize,
) -> Option<(i32, usize)> {
    let mut len = 0;
    let mut w = -1;
    for &id in ids {
        let row = report.rows[id as usize];
        *budget = budget.checked_sub(row.span.len as usize)?;
        w = w.max(row.adaptive);
        'candidate: for &x in &report.masks[row.span.indices()] {
            let mut i = 0;
            while i < len {
                let y = out[i];
                if y & x == x {
                    continue 'candidate;
                }
                if y & x == y {
                    len -= 1;
                    out[i] = out[len];
                } else {
                    i += 1;
                }
            }
            *out.get_mut(len)? = x;
            len += 1;
        }
    }
    out[..len].sort_unstable();
    Some((w, len))
}

fn sort_eight(a: &mut [u32; 8]) {
    // 8-input sorting network
    for (i, j) in [
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (2, 4),
        (3, 5),
        (1, 4),
        (3, 6),
        (1, 2),
        (3, 4),
        (5, 6),
    ] {
        (a[i], a[j]) = (a[i].min(a[j]), a[i].max(a[j]));
    }
}

// Eight slots, at most one mask per child. In sorted order every
// dominated mask and all but the last duplicate have a later cover.
// Zero padding is harmless in a nonempty downset. Reject it for all X.
fn quick_pick(report: &Report, ids: &[u32], out: &mut [u32; FRONTIER]) -> Option<(i32, usize)> {
    if ids.len() > 8 {
        return None;
    }
    let mut a = [0u32; 8];
    let mut w = -1;
    for (i, &id) in ids.iter().enumerate() {
        let row = report.rows[id as usize];
        if row.span.len > 1 {
            return None;
        }
        if row.span.len == 1 {
            a[i] = report.masks[row.span.start as usize];
        }
        w = w.max(row.adaptive);
    }
    sort_eight(&mut a);
    let mut len = 0;
    if w >= 0 {
        for i in 0..8 {
            let x = a[i];
            let mut keep = true;
            for &y in &a[i + 1..] {
                keep &= x & y != x;
            }
            out[len] = x;
            len += keep as usize;
        }
    }
    Some((w, len))
}

fn singleton_all(report: &Report, ids: &[u32], out: &mut [u32; FRONTIER]) -> Option<(i32, usize)> {
    let mut x = u32::MAX;
    let mut w = 32;
    for &id in ids {
        let row = report.rows[id as usize];
        match row.span.len {
            0 => return Some((-1, 0)),
            1 => x &= report.masks[row.span.start as usize],
            _ => return None,
        }
        w = w.min(row.adaptive);
    }
    out[0] = x;
    Some((w, 1))
}

// Singletons cost at most a linear scan of the arcs. Charge every
// input mask consumed by a general union or intersection separately.
// No trial output escapes on exhaustion. Allocation errors propagate.
fn small(dag: &Dag, mut budget: usize) -> Result<Option<(Report, Metrics)>> {
    debug_assert!((7..=12).contains(&dag.bits));
    let mut report = Report::new(dag.gates.len())?;
    report.masks = buffer(dag.gates.len())?;
    let mut front = [0; FRONTIER];
    let start = budget;
    for gate in &dag.gates {
        let base = report.masks.len();
        let adaptive = match gate {
            Gate::Closed => -1,
            Gate::Exit(m) => {
                reserve(&mut report.masks, 1, LIMITS.output, "output limit")?;
                report.masks.push(*m);
                m.count_ones() as i32
            }
            Gate::Fork(op, range) => {
                let ids = &dag.arcs[range.clone()];
                if ids.len() == 1 {
                    report.push(report.rows[ids[0] as usize], LIMITS.output)?;
                    continue;
                }
                let joined = match op {
                    Join::Pick => quick_pick(&report, ids, &mut front)
                        .or_else(|| stream_pick(&report, ids, &mut front, &mut budget)),
                    Join::All => singleton_all(&report, ids, &mut front)
                        .or_else(|| local_all(&report, ids, dag.bits, &mut front, &mut budget)),
                };
                let Some((w, n)) = joined else {
                    return Ok(None);
                };
                reserve(&mut report.masks, n, LIMITS.output, "output limit")?;
                report.masks.extend_from_slice(&front[..n]);
                w
            }
        };
        let span = Span {
            start: base as u32,
            len: (report.masks.len() - base) as u32,
        };
        report.push(
            Row {
                span,
                free: 0,
                adaptive,
            },
            LIMITS.output,
        )?;
    }
    let work = Metrics {
        calls: start - budget,
        bytes: report.bytes(),
        ..Metrics::default()
    };
    Ok(Some((report, work)))
}

// Prefer diagram sharing when the first exits cover much of the
// same support. This bounded sample affects only the cost of selection.
fn dense_exits(dag: &Dag) -> bool {
    let (mut n, mut support, mut count) = (0, 0u32, 0);
    for gate in dag.gates.iter().take(16) {
        if let Gate::Exit(mask) = gate {
            support |= mask;
            count += mask.count_ones();
            n += 1;
        }
    }
    n >= 4 && count * 4 > 3 * n * support.count_ones()
}

fn evaluate(dag: &Dag) -> Result<(Report, Metrics)> {
    if dag.bits <= 6 {
        return one_word(dag);
    }
    // Two groups of six bits bound scratch at two 64-word blocks.
    // Heavily reused inputs tend to favor the diagram's shared results.
    if dag.bits <= 12 && dag.arcs.len() <= 2 * dag.gates.len() && !dense_exits(dag) {
        if let Some(result) = small(dag, ARCS)? {
            return Ok(result);
        }
    }
    diagram(dag)
}

fn read_dag() -> Result<Dag> {
    let mut input = Vec::new();
    let mut source = io::stdin().lock();
    loop {
        let chunk = source.fill_buf().map_err(|_| "stdin")?;
        let n = chunk.len();
        if n == 0 {
            break;
        }
        reserve(&mut input, n, INPUT, "input limit")?;
        input.extend_from_slice(chunk);
        source.consume(n);
    }
    parse(std::str::from_utf8(&input).map_err(|_| "invalid encoding")?)
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if args.next().is_none() {
        match mode.as_deref() {
            None => {
                menu_checks::check();
                return Ok(());
            }
            Some(s) if s == "--cases" => {
                let (report, _) = evaluate(&read_dag()?)?;
                return report
                    .write(io::BufWriter::new(io::stdout().lock()))
                    .map_err(|_| "stdout");
            }
            Some(s) if s == "--bench" => return menu_bench::sweep(),
            Some(s) if s == "--bench-cases" => return menu_bench::time("input", &read_dag()?),
            _ => (),
        }
    }
    Err("usage: menu [--cases | --bench | --bench-cases]")
}

fn main() {
    if let Err(message) = run() {
        eprintln!("menu: {message}");
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::menu_checks;
    #[test]
    fn all_pairs() {
        menu_checks::all_pairs();
    }
    #[test]
    fn span_merges() {
        menu_checks::span_merges();
    }
    #[test]
    fn small_frontiers() {
        menu_checks::small_frontiers();
    }
    #[test]
    fn small_dags() {
        menu_checks::small_dags();
    }
    #[test]
    fn wide_dags() {
        menu_checks::wide_dags();
    }
    #[test]
    fn hidden_signal() {
        menu_checks::hidden_signal();
    }
    #[test]
    fn limits() {
        menu_checks::limits();
    }
    #[test]
    fn malformed() {
        menu_checks::malformed();
    }
    #[test]
    fn independent_axes() {
        menu_checks::independent_axes();
    }
    #[test]
    fn cycle_orders() {
        menu_checks::cycle_orders();
    }
}
