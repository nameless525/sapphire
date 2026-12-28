//! Offline authoring. Which binary posting can a delayed launch feed certify?
//! Input rows identify histories. Only arrival times and silence are observable.
#![forbid(unsafe_code)]

use std::cmp::Reverse;
use std::io::{self, BufRead, Write};
use std::ops::Range;

mod clock_bench;

type Result<T> = std::result::Result<T, &'static str>;
const WIDTH: usize = 16;
const ROWS: usize = 1 << 18;
const LAGS: usize = 1 << 16;
const INPUT: usize = 64 << 20;
const WORK: usize = 1 << 28;
const LIMIT: &str = "coordinate scan limit";
const MEMORY: &str = "allocation failed";

fn reserve<T>(n: usize) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| MEMORY)?;
    Ok(v)
}

fn bytes<T>(v: &Vec<T>) -> usize {
    v.capacity() * std::mem::size_of::<T>()
}

type Ticks = [u32; WIDTH];

struct Row {
    id: u32,
    tick: Ticks,
}

struct Case {
    k: usize,
    lags: usize,
    sides: [Vec<Row>; 2],
}

fn number(word: Option<&str>) -> Result<u32> {
    let digits = word.ok_or("missing number")?;
    if !digits.bytes().all(|ch| ch.is_ascii_digit()) {
        return Err("expected unsigned decimal");
    }
    digits.parse().map_err(|_| "number out of range")
}

fn parse(text: &str) -> Result<Case> {
    if text.len() > INPUT || !text.is_ascii() {
        return Err("input size or encoding");
    }
    let mut lines = text.lines();
    let mut header = lines
        .next()
        .ok_or("missing header")?
        .split_ascii_whitespace();
    if header.next() != Some("m7-clock") || header.next() != Some("1") {
        return Err("wrong format or version");
    }
    let k = number(header.next())? as usize;
    let n = number(header.next())? as usize;
    let last = number(header.next())? as usize;
    if !(1..=WIDTH).contains(&k)
        || !(1..=ROWS).contains(&n)
        || last >= LAGS
        || header.next().is_some()
    {
        return Err("invalid header");
    }
    let zero = lines
        .clone()
        .take(n)
        .filter(|s| s.split_ascii_whitespace().next() == Some("0"))
        .count();
    let mut sides = [reserve(zero)?, reserve(n - zero)?];
    for id in 1..=n as u32 {
        let mut fields = lines
            .next()
            .ok_or("missing history")?
            .split_ascii_whitespace();
        let side = match fields.next() {
            Some("0") => 0,
            Some("1") => 1,
            _ => return Err("expected binary posting"),
        };
        let mut tick = [0; WIDTH];
        for t in &mut tick[..k] {
            *t = number(fields.next())?;
        }
        if fields.next().is_some() {
            return Err("trailing field");
        }
        sides[side].push(Row { id, tick });
    }
    if lines.next().is_some() {
        return Err("trailing line");
    }
    Ok(Case {
        k,
        lags: last + 1,
        sides,
    })
}

fn read_case() -> Result<Case> {
    let mut data = Vec::new();
    let mut input = io::stdin().lock();
    loop {
        let block = input.fill_buf().map_err(|_| "stdin")?;
        let len = block.len();
        if len == 0 {
            break;
        }
        let wanted = data.len() + len;
        if wanted > INPUT {
            return Err("input limit");
        }
        if wanted > data.capacity() {
            data.try_reserve_exact(wanted.next_power_of_two() - data.len())
                .map_err(|_| MEMORY)?;
        }
        data.extend_from_slice(block);
        input.consume(len);
    }
    parse(std::str::from_utf8(&data).map_err(|_| "invalid encoding")?)
}

// The search uses boxes of histories with one label. Median splits bound
// recursion even when almost every tick on the chosen axis is identical.
struct Node {
    low: Ticks,
    high: Ticks,
    first: u32,
    span: Range<usize>,
    split: Option<[usize; 2]>,
}

struct Bounds<'a> {
    low: &'a Ticks,
    high: &'a Ticks,
    first: u32,
}

impl Row {
    fn bounds(&self) -> Bounds<'_> {
        Bounds {
            low: &self.tick,
            high: &self.tick,
            first: self.id,
        }
    }
}

impl Node {
    fn bounds(&self) -> Bounds<'_> {
        Bounds {
            low: &self.low,
            high: &self.high,
            first: self.first,
        }
    }
}

struct Tree<'a> {
    rows: &'a [Row],
    order: Vec<usize>,
    nodes: Vec<Node>,
}

impl<'a> Tree<'a> {
    fn new(rows: &'a [Row], k: usize) -> Result<Self> {
        let mut order = reserve(rows.len())?;
        order.extend(0..rows.len());
        // Every non-root leaf got at least four rows. Store the root last.
        let nodes = reserve((rows.len() / 2).max(1))?;
        let mut tree = Self { rows, order, nodes };
        tree.build(0..rows.len(), k);
        Ok(tree)
    }

    fn build(&mut self, mut span: Range<usize>, k: usize) -> usize {
        let mut low = [u32::MAX; WIDTH];
        let mut high = [0; WIDTH];
        let mut first = u32::MAX;
        for &idx in &self.order[span.clone()] {
            let row = &self.rows[idx];
            first = first.min(row.id);
            for i in 0..k {
                low[i] = low[i].min(row.tick[i]);
                high[i] = high[i].max(row.tick[i]);
            }
        }
        let axis = (0..k).max_by_key(|&i| high[i] - low[i]).unwrap();
        let split = if low[axis] == high[axis] {
            // Identical histories. Only the least ID can win a tie.
            let slice = &mut self.order[span.clone()];
            slice[0] = *slice.iter().min_by_key(|&&i| self.rows[i].id).unwrap();
            span.end = span.start + 1;
            None
        } else if span.len() > 7 {
            let m = span.len() / 2;
            self.order[span.clone()]
                .select_nth_unstable_by_key(m, |&i| (self.rows[i].tick[axis], self.rows[i].id));
            let mid = span.start + m;
            let left = self.build(span.start..mid, k);
            let right = self.build(mid..span.end, k);
            Some([left, right])
        } else {
            None
        };
        self.nodes.push(Node {
            low,
            high,
            first,
            span,
            split,
        });
        self.nodes.len() - 1
    }

    fn bytes(&self) -> usize {
        bytes(&self.order) + bytes(&self.nodes)
    }
}

// Maximize delay-adjusted time, then minimize the two original row numbers.
// A finite separating time is strictly before the later launch, even at
// the largest legal tick. This leaves u32::MAX free for infinity.
type Ids = Reverse<[u32; 2]>;
type Score = (u32, Ids);
const INF: u32 = u32::MAX;
const EMPTY: Score = (0, Reverse([u32::MAX; 2]));

#[derive(Default)]
struct Metrics {
    bytes: usize,
    boxes: u64,
    pairs: u64,
    charged: usize,
}

struct Sweep {
    k: usize,
    rises: Vec<Score>,
    infinite: (usize, Ids),
    work: Metrics,
    budget: usize,
    flip: bool,
}

impl Sweep {
    // Each new score holds from its lag onward as a lower bound. The
    // indexed version stores prefix maxima in a zero-based Fenwick tree.
    // The flat control only checks two cells until final prefix decoding.
    fn lower<const INDEX: bool>(&self, mut lag: usize) -> Score {
        let mut known = self.rises[lag];
        if !INDEX {
            return known.max(self.rises[0]);
        }
        loop {
            let start = lag & (lag + 1);
            if start == 0 {
                return known;
            }
            lag = start - 1;
            known = known.max(self.rises[lag]);
        }
    }

    fn raise<const INDEX: bool>(&mut self, mut lag: usize, score: Score) {
        if score.0 == INF && lag <= self.infinite.0 {
            self.infinite = (lag, score.1);
        }
        while lag < self.rises.len() && self.rises[lag] < score {
            self.rises[lag] = score;
            if !INDEX {
                break;
            }
            lag |= lag + 1;
        }
    }

    // A box pair can improve the envelope only where *no* coordinate
    // already certifies separation by the incumbent time. One successful
    // coordinate certifies a whole lag interval. For singleton pairs the
    // bounds are exact, so unresolved intervals yield actual witnesses.
    fn inspect<const POINT: bool, const INDEX: bool>(
        &mut self,
        x: Bounds,
        y: Bounds,
    ) -> Result<bool> {
        if POINT {
            self.work.pairs += 1;
        } else {
            self.work.boxes += 1;
        }
        let ids = Reverse(if self.flip {
            [y.first, x.first]
        } else {
            [x.first, y.first]
        });
        let stop = if !INDEX || self.infinite.1 >= ids {
            self.infinite.0
        } else {
            self.rises.len()
        };
        let mut lag = 0;
        while lag < stop {
            self.work.charged += self.k;
            if self.work.charged > self.budget {
                return Err(LIMIT);
            }
            let known = self.lower::<INDEX>(lag);
            if known >= (INF, ids) {
                break;
            }
            let mut covered = lag;
            let mut best = INF;
            let mut jump = stop;
            for i in 0..self.k {
                let upper = x.high[i].min(y.high[i]);
                let gap = x.low[i].max(y.low[i]).saturating_sub(upper) as usize;
                if gap <= covered {
                    continue;
                }
                // The flat control visits pairs in ID order, so ties
                // never improve on an already recorded score.
                let covered_now = if INDEX {
                    (upper, ids) <= known
                } else {
                    known != EMPTY && upper <= known.0
                };
                if covered_now {
                    if gap >= stop {
                        return Ok(false);
                    }
                    covered = gap;
                } else if POINT && upper < best {
                    best = upper;
                    jump = gap;
                }
            }
            if covered > lag {
                lag = covered;
            } else if POINT {
                self.raise::<INDEX>(lag, (best, ids));
                lag = jump;
            } else {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // Keep the query a point. Its launch coordinates remain coupled
    // even where separate interval extrema would give a very loose bound.
    fn lookup(&mut self, x: &Row, tree: &Tree, index: usize) -> Result<()> {
        let node = &tree.nodes[index];
        if node.span.len() > 1 && !self.inspect::<false, true>(x.bounds(), node.bounds())? {
            return Ok(());
        }
        if let Some(children) = node.split {
            for child in children {
                self.lookup(x, tree, child)?;
            }
        } else {
            for &p in &tree.order[node.span.clone()] {
                self.inspect::<true, true>(x.bounds(), tree.rows[p].bounds())?;
            }
        }
        Ok(())
    }

    fn pairs<const INDEX: bool>(&mut self, a: &[Row], b: &[Row]) -> Result<()> {
        for x in a {
            for y in b {
                if self.infinite.0 == 0 {
                    // Input order is lexicographic. No later tie can win.
                    return Ok(());
                }
                self.inspect::<true, INDEX>(x.bounds(), y.bounds())?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Method {
    Sorted,
    Flat,
    Indexed,
    Boxes,
}

fn solve(case: &Case, method: Method, budget: usize) -> Result<(Vec<Score>, Metrics)> {
    let [a, b] = &case.sides;
    let mut rises = reserve(case.lags)?;
    let work = Metrics {
        bytes: bytes(&rises),
        ..Metrics::default()
    };
    if a.is_empty() || b.is_empty() {
        rises.resize(case.lags, (0, Reverse([0, 0])));
        return Ok((rises, work));
    }
    rises.resize(case.lags, EMPTY);
    let mut sweep = Sweep {
        k: case.k,
        rises,
        infinite: (case.lags, EMPTY.1),
        work,
        budget,
        flip: false,
    };
    match method {
        Method::Sorted => clock_bench::sorted(&mut sweep, a, b)?,
        Method::Flat => sweep.pairs::<false>(a, b)?,
        Method::Indexed => sweep.pairs::<true>(a, b)?,
        Method::Boxes => {
            // Index the smaller label class. Always return IDs in label order.
            sweep.flip = a.len() < b.len();
            let (queries, indexed) = if sweep.flip { (b, a) } else { (a, b) };
            let tree = Tree::new(indexed, case.k)?;
            sweep.work.bytes += tree.bytes();
            for x in queries {
                sweep.lookup(x, &tree, tree.nodes.len() - 1)?;
            }
        }
    }
    // A Fenwick cell includes its own lag and no future lag. The same
    // linear prefix pass therefore decodes both representations.
    let mut best = EMPTY;
    for rise in &mut sweep.rises {
        best = best.max(*rise);
        *rise = best;
    }
    Ok((sweep.rises, sweep.work))
}

fn write_rows(rows: &[Score], mut out: impl Write) -> io::Result<()> {
    for (lag, &(base, Reverse([x, y]))) in rows.iter().enumerate() {
        if base == INF {
            writeln!(out, "{lag} inf {x} {y}")?;
        } else {
            let tick = if x == 0 { 0 } else { base + lag as u32 };
            writeln!(out, "{lag} {tick} {x} {y}")?;
        }
    }
    out.flush()
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if args.next().is_none() {
        match mode.as_deref() {
            None => {
                let case = parse("m7-clock 1 2 2 4\n0 0 10\n1 1 14\n")?;
                let (rows, _) = solve(&case, Method::Boxes, WORK)?;
                let mut out = Vec::new();
                write_rows(&rows, &mut out).map_err(|_| "write failed")?;
                assert_eq!(out, b"0 0 1 2\n1 11 1 2\n2 12 1 2\n3 13 1 2\n4 inf 1 2\n");
                println!("clock filter passed");
                return Ok(());
            }
            Some(s) if s == "--cases" || s == "--pairs" => {
                let method = if s == "--cases" {
                    Method::Boxes
                } else {
                    Method::Flat
                };
                let (rows, _) = solve(&read_case()?, method, WORK)?;
                return write_rows(&rows, io::BufWriter::new(io::stdout().lock()))
                    .map_err(|_| "stdout");
            }
            Some(s) if s == "--bench-cases" => return clock_bench::time("input", &read_case()?),
            Some(s) if s == "--bench" => return clock_bench::sweep(),
            _ => (),
        }
    }
    Err("usage: clock_filter [--cases | --pairs | --bench | --bench-cases]")
}

fn main() {
    if let Err(err) = run() {
        eprintln!("clock_filter: {err}");
        std::process::exit(2);
    }
}

#[cfg(test)]
mod clock_tests;
