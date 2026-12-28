//! Offline deadlines for safe actions from delayed and possibly lost receipts.
//! rustc --edition=2021 -D warnings -O -C overflow-checks=yes silence.rs
//!
//! Stdin: m7-silence 1 K A N, then N lines of mask and K launch ticks,
//! then one or more lines of L e. Bit a forbids action a (low bit first).
//! Each ticket reports its arrival at launch + an independent lag in 0..=L,
//! except for up to e tickets lost forever in each possible history.
//! Stdout: L e first_safe_tick id1 ... idA in query order. The one-based
//! IDs forbid the corresponding actions at a shared prefix one tick earlier.
//! "inf" gives a permanent collision. A zero deadline gives all-zero IDs.
//! --bench adds single-run solve timing and counts to stderr.
//! --check runs a built-in three-way collision check without reading stdin.
#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};
use std::time::Instant;

type Result<T> = std::result::Result<T, &'static str>;
const WIDTH: usize = 16;
const ROWS: usize = 1 << 18;
const INCIDENCES: usize = 1 << 18;
const QUERIES: usize = 1 << 16;
const BYTES: usize = 64 << 20;
const WORK: usize = 1 << 28;
const INF: u64 = u64::MAX;
const MEMORY: &str = "allocation failed";
const LIMIT: &str = "search limit";

type Ticks = [u32; WIDTH];
type Product = [usize; WIDTH];

struct Row {
    mask: u32,
    tick: Ticks,
}

struct Case {
    k: usize,
    actions: usize,
    rows: Vec<Row>,
    queries: Vec<(u32, usize)>,
}

fn reserve<T>(n: usize) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| MEMORY)?;
    Ok(v)
}

fn number(token: Option<&str>) -> Result<u32> {
    let s = token.ok_or("missing number")?;
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err("expected unsigned decimal");
    }
    s.parse().map_err(|_| "number out of range")
}

fn parse(text: &str) -> Result<Case> {
    if text.len() > BYTES || !text.is_ascii() {
        return Err("input size or encoding");
    }
    let mut lines = text.lines();
    let mut h = lines
        .next()
        .ok_or("missing header")?
        .split_ascii_whitespace();
    if h.next() != Some("m7-silence") || h.next() != Some("1") {
        return Err("wrong format or version");
    }
    let k = number(h.next())? as usize;
    let actions = number(h.next())? as usize;
    let n = number(h.next())? as usize;
    if !(1..=WIDTH).contains(&k)
        || !(1..=WIDTH).contains(&actions)
        || !(1..=ROWS).contains(&n)
        || h.next().is_some()
    {
        return Err("invalid header");
    }

    let mut rows = reserve(n)?;
    let mut incidences = 0;
    for _ in 0..n {
        let mut fields = lines
            .next()
            .ok_or("missing history")?
            .split_ascii_whitespace();
        let mask = number(fields.next())?;
        if mask >= 1 << actions {
            return Err("invalid forbidden mask");
        }
        incidences += mask.count_ones() as usize;
        if incidences > INCIDENCES {
            return Err("too many forbidden action incidences");
        }
        let mut tick = [0; WIDTH];
        for x in &mut tick[..k] {
            *x = number(fields.next())?;
        }
        if fields.next().is_some() {
            return Err("trailing history field");
        }
        rows.push(Row { mask, tick });
    }
    let count = lines.clone().count();
    if !(1..=QUERIES).contains(&count) {
        return Err("invalid query count");
    }
    let mut queries = reserve(count)?;
    for line in lines {
        let mut pair = line.split_ascii_whitespace();
        let lag = number(pair.next())?;
        let e = number(pair.next())? as usize;
        if e > k || pair.next().is_some() {
            return Err("invalid query");
        }
        queries.push((lag, e));
    }
    Ok(Case {
        k,
        actions,
        rows,
        queries,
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
        if wanted > BYTES {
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

// One balanced tree per action. A leaf is a single forbidden launch vector,
// even if several histories supply it. Internal boxes relax the correlations
// between tickets. Subdividing the widest side restores them exactly.
struct Node {
    low: Ticks,
    high: Ticks,
    width: u32,
    id: u32,
    children: [usize; 2],
}

fn build(nodes: &mut Vec<Node>, case: &Case, rows: &mut [usize]) -> usize {
    let mut low = [u32::MAX; WIDTH];
    let mut high = [0; WIDTH];
    for &r in rows.iter() {
        for j in 0..case.k {
            let x = case.rows[r].tick[j];
            low[j] = low[j].min(x);
            high[j] = high[j].max(x);
        }
    }
    let axis = (0..case.k).max_by_key(|&j| high[j] - low[j]).unwrap();
    let width = high[axis] - low[axis];
    let (id, children) = if width == 0 {
        (*rows.iter().min().unwrap() as u32 + 1, [0, 0])
    } else {
        let m = rows.len() / 2;
        rows.select_nth_unstable_by_key(m, |&r| (case.rows[r].tick[axis], r));
        let (a, b) = rows.split_at_mut(m);
        let left = build(nodes, case, a);
        let right = build(nodes, case, b);
        (0, [left, right])
    };
    nodes.push(Node {
        low,
        high,
        width,
        id,
        children,
    });
    nodes.len() - 1
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Witness {
    // Deadline before adding the lag. The full u32 range is attainable.
    base: u64,
    ids: [u32; WIDTH],
}

// For fixed e a tuple's base is nondecreasing in lag. An improvement at
// one lag certifies that same lower bound at every larger requested lag.
// Store prefix maxima in a zero-based Fenwick tree over just the requests.
struct Curve {
    e: usize,
    lags: Vec<u32>,
    rises: Vec<Option<Witness>>,
}

impl Curve {
    fn lower(&self, mut i: usize) -> Option<u64> {
        let mut best = None;
        loop {
            best = best.max(self.rises[i].map(|w| w.base));
            let first = i & (i + 1);
            if first == 0 {
                return best;
            }
            i = first - 1;
        }
    }

    fn raise(&mut self, mut i: usize, witness: Witness) {
        while i < self.rises.len() && self.rises[i].map(|w| w.base) < Some(witness.base) {
            self.rises[i] = Some(witness);
            i |= i + 1;
        }
    }

    fn finish(&mut self) {
        let mut best = None;
        for entry in &mut self.rises {
            if entry.map(|w| w.base) > best.map(|w: Witness| w.base) {
                best = *entry;
            }
            *entry = best;
        }
    }
}

#[derive(Debug, Default)]
struct Stats {
    nodes: usize,
    products: usize,
    points: usize,
    segments: usize,
    charged: usize,
}

struct Sweep {
    k: usize,
    max_lag: u32,
    curves: Vec<Curve>,
    stats: Stats,
    budget: usize,
}

impl Sweep {
    fn visit(&mut self, product: &[usize], nodes: &[Node], leaf: bool) -> Result<bool> {
        self.stats.products += 1;
        self.stats.points += usize::from(leaf);
        let mut gaps = [0; WIDTH];
        for (j, gap) in gaps[..self.k].iter_mut().enumerate() {
            let mut latest = 0;
            let mut earliest = u32::MAX;
            for &p in product {
                latest = latest.max(nodes[p].low[j]);
                earliest = earliest.min(nodes[p].high[j]);
            }
            *gap = latest.saturating_sub(earliest);
        }
        let mut start = 0;
        loop {
            self.stats.charged += product.len() * self.k + self.curves.len();
            if self.stats.charged > self.budget {
                return Err(LIMIT);
            }
            self.stats.segments += 1;
            // Any ticket whose minimum possible spread exceeds the lag
            // must stay absent on a shared prefix. The rest may be ignored
            // for an upper bound. At a leaf they all report at their latest
            // launch, censored until that tick.
            let mut forced = [0; WIDTH];
            let mut size = 0;
            let mut stop = INF;
            for (j, &gap) in gaps[..self.k].iter().enumerate() {
                if gap > start {
                    stop = stop.min(u64::from(gap));
                    forced[size] = j;
                    size += 1;
                }
            }

            // Forced absences cost one loss apiece from launch+lag onward.
            // The first history to incur its (e+1)-th forced loss breaks
            // the collision. Node highs bound this order statistic above.
            let mut upper = [INF; WIDTH + 1];
            for &p in product {
                let mut times = [0; WIDTH];
                for i in 0..size {
                    times[i] = nodes[p].high[forced[i]];
                }
                times[..size].sort_unstable();
                for i in 0..size {
                    upper[i] = upper[i].min(u64::from(times[i]));
                }
            }

            // Same bound on [start,stop). Compare only at the first
            // requested lag in the segment since the lower bound rises.
            for curve in &mut self.curves {
                let i = curve.lags.partition_point(|&lag| lag < start);
                if i == curve.lags.len() || u64::from(curve.lags[i]) >= stop {
                    continue;
                }
                let base = upper[curve.e];
                if Some(base) > curve.lower(i) {
                    if !leaf {
                        return Ok(true);
                    }
                    let mut ids = [0; WIDTH];
                    for (a, &p) in product.iter().enumerate() {
                        ids[a] = nodes[p].id;
                    }
                    curve.raise(i, Witness { base, ids });
                }
            }
            if stop > u64::from(self.max_lag) {
                return Ok(false);
            }
            start = stop as u32;
        }
    }
}

fn solve(case: &Case, budget: usize) -> Result<(Vec<Witness>, Stats)> {
    let mut answers = reserve(case.queries.len())?;
    let mut counts = [0; WIDTH];
    for (i, r) in case.rows.iter().enumerate() {
        if r.mask == (1 << case.actions) - 1 {
            // This history admits no safe action, even if identified.
            let mut ids = [0; WIDTH];
            ids[..case.actions].fill(i as u32 + 1);
            answers.resize(case.queries.len(), Witness { base: INF, ids });
            return Ok((answers, Stats::default()));
        }
        for (a, count) in counts[..case.actions].iter_mut().enumerate() {
            *count += ((r.mask >> a) & 1) as usize;
        }
    }
    if counts[..case.actions].contains(&0) {
        answers.resize(case.queries.len(), Witness::default());
        return Ok((answers, Stats::default()));
    }
    let mut nodes = reserve(2 * counts.iter().sum::<usize>())?;
    let mut root = [0; WIDTH];
    for (a, p) in root[..case.actions].iter_mut().enumerate() {
        let mut rows = reserve(counts[a])?;
        rows.extend((0..case.rows.len()).filter(|&r| case.rows[r].mask & (1 << a) != 0));
        *p = build(&mut nodes, case, &mut rows);
    }

    let mut curves = reserve(case.k + 1)?;
    let mut map = [0; WIDTH + 1];
    for (e, slot) in map[..=case.k].iter_mut().enumerate() {
        let count = case.queries.iter().filter(|q| q.1 == e).count();
        if count == 0 {
            continue;
        }
        let mut lags = reserve(count)?;
        lags.extend(case.queries.iter().filter(|q| q.1 == e).map(|q| q.0));
        lags.sort_unstable();
        lags.dedup();
        let mut rises = reserve(lags.len())?;
        rises.resize(lags.len(), None);
        *slot = curves.len();
        curves.push(Curve { e, lags, rises });
    }
    let mut sweep = Sweep {
        k: case.k,
        max_lag: case.queries.iter().map(|q| q.0).max().unwrap(),
        curves,
        stats: Stats {
            nodes: nodes.len(),
            ..Stats::default()
        },
        budget,
    };

    // A conflict picks one history per forbidden action, with repetitions
    // allowed. Traverse the product of action trees without materializing
    // it. Each median split adds at most one pending sibling per level.
    let mut pending: Vec<Product> = reserve(1 + case.actions * ROWS.ilog2() as usize)?;
    pending.push(root);
    while let Some(mut group) = pending.pop() {
        let product = &group[..case.actions];
        let split = (0..case.actions)
            .max_by_key(|&a| nodes[group[a]].width)
            .unwrap();
        let node = &nodes[group[split]];
        if sweep.visit(product, &nodes, node.width == 0)? {
            for p in node.children {
                group[split] = p;
                pending.push(group);
            }
        }
    }
    for curve in &mut sweep.curves {
        curve.finish();
    }
    for &(lag, e) in &case.queries {
        let curve = &sweep.curves[map[e]];
        let i = curve.lags.binary_search(&lag).unwrap();
        let mut answer = curve.rises[i].ok_or("missing witness")?;
        if lag == 0 && answer.base == 0 {
            answer = Witness::default();
        }
        answers.push(answer);
    }
    Ok((answers, sweep.stats))
}

fn write_rows(case: &Case, rows: &[Witness], mut out: impl Write) -> io::Result<()> {
    for (&(lag, e), w) in case.queries.iter().zip(rows) {
        write!(out, "{lag} {e} ")?;
        if w.base == INF {
            write!(out, "inf")?;
        } else {
            let tick = if w.ids[0] == 0 {
                0
            } else {
                w.base + u64::from(lag)
            };
            write!(out, "{tick}")?;
        }
        for &id in &w.ids[..case.actions] {
            write!(out, " {id}")?;
        }
        writeln!(out)?;
    }
    out.flush()
}

fn check() -> Result<()> {
    // Every pair permits an action. All three observations are needed to
    // rule one out for each action. Exercise distinct losses and a tie.
    let c = parse("m7-silence 1 2 3 3\n1 0 9\n2 2 5\n4 1 6\n4 0\n0 0\n2 0\n1 1\n2 1\n2 0\n")?;
    let (rows, _) = solve(&c, WORK)?;
    let mut out = Vec::new();
    write_rows(&c, &rows, &mut out).map_err(|_| "write failed")?;
    let expected =
        b"4 0 inf 1 2 3\n0 0 0 0 0 0\n2 0 7 1 2 3\n1 1 6 1 2 3\n2 1 inf 1 2 3\n2 0 7 1 2 3\n";
    if out != expected {
        return Err("silence check failed");
    }
    Ok(())
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let bench = match (args.next().as_deref(), args.next()) {
        (None, None) => false,
        (Some(mode), None) if mode == "--bench" => true,
        (Some(mode), None) if mode == "--check" => {
            check()?;
            return writeln!(io::stdout().lock(), "silence check passed").map_err(|_| "stdout");
        }
        _ => return Err("usage: silence [--bench | --check]"),
    };
    let case = read_case()?;
    let start = Instant::now();
    let (answers, stats) = solve(&case, WORK)?;
    if bench {
        eprintln!(
            "nodes={} products={} points={} segments={} work={} solve_ns={}",
            stats.nodes,
            stats.products,
            stats.points,
            stats.segments,
            stats.charged,
            start.elapsed().as_nanos()
        );
    }
    write_rows(&case, &answers, io::BufWriter::new(io::stdout().lock())).map_err(|_| "stdout")
}

fn main() {
    if let Err(e) = run() {
        eprintln!("silence: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn rendered(text: &str) -> String {
        let c = parse(text).unwrap();
        let (rows, _) = solve(&c, WORK).unwrap();
        let mut out = Vec::new();
        write_rows(&c, &rows, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn triple_conflict_and_gap_boundaries() {
        check().unwrap();
    }

    #[test]
    fn simultaneous_and_distinct_per_history_losses() {
        assert_eq!(
            rendered("m7-silence 1 3 2 2\n1 0 7 7\n2 7 0 7\n0 1\n6 1\n7 1\n0 2\n"),
            "0 1 7 1 2\n6 1 13 1 2\n7 1 inf 1 2\n0 2 inf 1 2\n"
        );
        assert_eq!(
            rendered("m7-silence 1 2 2 2\n1 3 3\n2 7 7\n0 1\n"),
            "0 1 3 1 2\n"
        );
    }

    #[test]
    fn wide_ticks_and_trivial_actions() {
        assert_eq!(
            rendered("m7-silence 1 2 2 2\n1 0 4294967295\n2 4294967295 0\n0 1\n4294967294 1\n4294967295 1\n"),
            "0 1 4294967295 1 2\n4294967294 1 8589934589 1 2\n4294967295 1 inf 1 2\n"
        );
        assert_eq!(
            rendered("m7-silence 1 1 3 1\n5 0\n99 1\n"),
            "99 1 0 0 0 0\n"
        );
        assert_eq!(rendered("m7-silence 1 1 1 1\n1 0\n0 0\n"), "0 0 inf 1\n");
        assert_eq!(
            rendered("m7-silence 1 1 3 3\n2 0\n5 0\n5 0\n0 0\n"),
            "0 0 inf 2 1 2\n"
        );
    }

    #[test]
    fn maximum_dimensions() {
        let mut c = Case {
            k: WIDTH,
            actions: WIDTH,
            rows: Vec::new(),
            queries: vec![(0, 0), (1, 1), (2, WIDTH - 1), (3, WIDTH)],
        };
        for i in 0..WIDTH {
            let mut tick = [9; WIDTH];
            tick[i] = 0;
            c.rows.push(Row { mask: 1 << i, tick });
        }
        let (v, _) = solve(&c, WORK).unwrap();
        assert_eq!(
            v.iter().map(|w| w.base).collect::<Vec<_>>(),
            vec![0, 9, 9, INF]
        );
        for w in &v[1..] {
            assert_eq!(w.ids, std::array::from_fn(|i| i as u32 + 1));
        }
    }

    #[test]
    fn strict_records_and_caps() {
        let legal = "m7-silence 1 2 2 2\n1 0 1\n2 1 0\n0 1\n1 0\n";
        for (from, to) in [
            ("m7-silence 1", "m7-silence 2"),
            ("2 2 2", "0 2 2"),
            ("2 2 2", "17 2 2"),
            ("2 2 2", "2 0 2"),
            ("2 2 2", "2 17 2"),
            ("2 2 2", "2 2 0"),
            ("2 2 2", "2 2 262145"),
            ("2 2 2", "2 2 2 1"),
            ("1 0 1", "4 0 1"),
            ("1 0 1", "1 +0 1"),
            ("1 0 1", "1 0 1 2"),
            ("1 0 1", "1 0 4294967296"),
            ("1 0 1", "1 0"),
            ("1 0 1", "1 0 ١"),
            ("0 1\n1 0\n", ""),
            ("0 1\n1 0\n", "1 0 0"),
            ("0 1\n1 0\n", "1 3"),
            ("0 1\n1 0\n", "4294967296 1"),
            ("0 1\n1 0\n", "-1 0"),
            ("0 1\n1 0\n", "0 0\n\n"),
        ] {
            assert!(
                parse(&legal.replacen(from, to, 1)).is_err(),
                "{from:?} -> {to:?}"
            );
        }
        let huge = format!(
            "m7-silence 1 1 16 16385\n{}0 0\n",
            "65535 0\n".repeat(16385)
        );
        assert!(parse(&huge).is_err());
        assert!(parse(&format!("{legal}{}", "0 0\n".repeat(QUERIES))).is_err());
        let c = parse(legal).unwrap();
        let (_, stats) = solve(&c, WORK).unwrap();
        assert_eq!(solve(&c, stats.charged - 1).unwrap_err(), LIMIT);
        assert!(solve(&c, stats.charged).is_ok());
    }

    // Independent tiny oracle. Enumerate every lag or permanent erasure
    // for each history. At each tick group censored observations literally.
    fn check_observations(c: &Case) {
        let (answers, _) = solve(c, WORK).unwrap();
        let last = c.rows.iter().flat_map(|r| &r.tick[..c.k]).max().unwrap();
        for (&(lag, e), w) in c.queries.iter().zip(answers) {
            let mut conflicts = Vec::new();
            for t in 0..=last + lag {
                let mut by_observation = BTreeMap::new();
                for (i, r) in c.rows.iter().enumerate() {
                    for mut code in 0..(lag + 2).pow(c.k as u32) {
                        let mut observation = [u32::MAX; 4];
                        let mut lost = 0;
                        for (j, arrival) in observation[..c.k].iter_mut().enumerate() {
                            let d = code % (lag + 2);
                            code /= lag + 2;
                            if d > lag {
                                lost += 1;
                            } else if r.tick[j] + d <= t {
                                *arrival = r.tick[j] + d;
                            }
                        }
                        if lost <= e {
                            let cell = by_observation.entry(observation).or_insert((0, 0u32));
                            cell.0 |= r.mask;
                            cell.1 |= 1 << i;
                        }
                    }
                }
                let bad: Vec<_> = by_observation
                    .into_values()
                    .filter(|(mask, _)| *mask == (1 << c.actions) - 1)
                    .map(|(_, rows)| rows)
                    .collect();
                if bad.is_empty() {
                    break;
                }
                conflicts.push(bad);
            }
            let expected = if conflicts.len() == (last + lag + 1) as usize {
                INF
            } else {
                conflicts.len() as u64
            };
            if expected == 0 {
                assert_eq!(w, Witness::default());
            } else {
                assert_eq!(
                    if w.base == INF {
                        INF
                    } else {
                        w.base + u64::from(lag)
                    },
                    expected
                );
                let mut ids = 0;
                for (a, &id) in w.ids[..c.actions].iter().enumerate() {
                    assert_ne!(c.rows[id as usize - 1].mask & (1 << a), 0);
                    ids |= 1 << (id - 1);
                }
                assert!(conflicts
                    .last()
                    .unwrap()
                    .iter()
                    .any(|&rows| rows & ids == ids));
            }
        }
    }

    #[test]
    fn all_binary_launch_triples() {
        for bits in 0..64 {
            let mut rows = Vec::new();
            for i in 0..3 {
                let mut tick = [0; WIDTH];
                tick[0] = (bits >> (2 * i)) & 1;
                tick[1] = (bits >> (2 * i + 1)) & 1;
                rows.push(Row { mask: 1 << i, tick });
            }
            let queries = (0..=1).flat_map(|l| (0..=2).map(move |e| (l, e))).collect();
            check_observations(&Case {
                k: 2,
                actions: 3,
                rows,
                queries,
            });
        }
    }

    #[test]
    fn seeded_small_scenes() {
        let mut seed = 987654321u32;
        let mut pick = |n| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((u64::from(seed) * n) >> 32) as usize
        };
        for _ in 0..384 {
            let k = pick(4) + 1;
            let actions = pick(4) + 2;
            let mut rows = Vec::new();
            for i in 0..actions + pick(4) {
                let mut tick = [0; WIDTH];
                for x in &mut tick[..k] {
                    *x = pick(5) as u32;
                }
                let mask = if i < actions {
                    1 << i
                } else {
                    pick((1 << actions) - 1) as u32
                };
                rows.push(Row { mask, tick });
            }
            let mut queries: Vec<_> = (0..=2)
                .rev()
                .flat_map(|l| (0..=k).map(move |e| (l, e)))
                .collect();
            queries.push(queries[0]);
            check_observations(&Case {
                k,
                actions,
                rows,
                queries,
            });
        }
    }
}
