//! AK16 presentation only. Standalone Rust control, no engine or third-party crates.
#![forbid(unsafe_code)]
use std::{hint::black_box, time::Instant};

const ALL: u16 = (1 << 9) - 1;
const LAZY_REBUILD_THRESHOLD: u16 = 17;

const REQ_MASKS: [u16; 16] = {
    let mut table = [0u16; 16];
    let mut req = 0usize;
    while req < 16 {
        let mut m = 0u16;
        let mut t = 0usize;
        while t < 16 {
            if (t & req) == req {
                m |= 1u16 << t;
            }
            t += 1;
        }
        table[req] = m;
        req += 1;
    }
    table
};

const FORB_MASKS: [u16; 16] = {
    let mut table = [0u16; 16];
    let mut forb = 0usize;
    while forb < 16 {
        let mut m = 0u16;
        let mut t = 0usize;
        while t < 16 {
            if (t & forb) == 0 {
                m |= 1u16 << t;
            }
            t += 1;
        }
        table[forb] = m;
        forb += 1;
    }
    table
};

#[derive(Copy, Clone)]
struct Entry {
    directions: u16, // bit zero is neutral
    required: u16,
    forbidden: u16,
    begin: u16,
    end: u16,
}

#[derive(Copy, Clone)]
struct Sample {
    direction: u8,
    tags: u16,
    phase: u16,
}

fn validate(rows: &[Entry]) {
    for r in rows {
        assert!(r.begin < r.end && r.directions != 0 && r.directions & !ALL == 0);
        assert_eq!(r.required & r.forbidden, 0);
    }
}

fn mask(rows: &[Entry]) -> Option<[u32; 9]> {
    if rows.len() > 32 {
        return None;
    }
    let mut lanes = [0u32; 9];
    for (i, row) in rows.iter().enumerate() {
        for (d, lane) in lanes.iter_mut().enumerate() {
            if row.directions & (1 << d) != 0 {
                *lane |= 1u32 << i;
            }
        }
    }
    Some(lanes)
}

// The borrow pins one validated immutable table. A new bank must bind afresh.
struct Bound<'a> {
    rows: &'a [Entry],
    lanes: Option<[u32; 9]>,
}

impl<'a> Bound<'a> {
    fn new(rows: &'a [Entry], cooked: Option<[u32; 9]>) -> Self {
        validate(rows);
        let lanes = cooked.filter(|m| Some(*m) == mask(rows));
        Self { rows, lanes }
    }

    // const COUNT compiles probe accounting out of the timed calls.
    // Identical algorithm for COUNT=true and COUNT=false (exact probe/timing parity).
    fn select<const INDEX: bool, const COUNT: bool>(&self, s: Sample) -> (Option<usize>, usize) {
        assert!(s.direction < 9);
        let mut visits = 0;
        if INDEX {
            if let Some(lanes) = &self.lanes {
                let mut eligible = lanes[s.direction as usize];
                while eligible != 0 {
                    let i = eligible.trailing_zeros() as usize;
                    eligible &= eligible - 1;
                    if COUNT {
                        visits += 1;
                    }
                    let r = &self.rows[i];
                    if s.phase >= r.begin
                        && s.phase < r.end
                        && s.tags & r.required == r.required
                        && s.tags & r.forbidden == 0
                    {
                        return (Some(i), visits);
                    }
                }
                return (None, visits);
            }
        }
        // Independent ordered scan. A legal first entry stops the search.
        for (i, r) in self.rows.iter().enumerate() {
            if COUNT {
                visits += 1;
            }
            if r.directions & (1u16 << s.direction) == 0 {
                continue;
            }
            if r.required & !s.tags != 0 || r.forbidden & s.tags != 0 {
                continue;
            }
            if (r.begin..r.end).contains(&s.phase) {
                return (Some(i), visits);
            }
        }
        (None, visits)
    }
}

// A separate optional representation for static tables shared by all headings.
// Each cell names the first authored ordinal. 32 means the intersection was empty.
#[derive(Clone, PartialEq, Eq)]
struct Grid {
    origin: u16,
    phase_shift: u8,
    tag_shift: u8,
    first: [[u8; 16]; 16],
}

// Retain these two axes separately when headings also restrict eligibility.
// Every bit refers to the original ordinal, including shadowed entries.
#[derive(Clone, PartialEq, Eq)]
struct Predicates {
    origin: u16,
    phase_shift: u8,
    tag_shift: u8,
    phases: [u32; 16],
    tags: [u32; 16],
}

impl Predicates {
    // Source rows must already be validated. Never round a phase boundary.
    fn cook(rows: &[Entry]) -> Option<Self> {
        if !(4..=32).contains(&rows.len()) {
            return None;
        }
        let mut origin = u16::MAX;
        let mut max_end = 0u16;
        let mut used = 0u16;
        for r in rows {
            if r.begin < origin {
                origin = r.begin;
            }
            if r.end > max_end {
                max_end = r.end;
            }
            used |= r.required | r.forbidden;
        }
        let width = max_end - origin;
        let phase_shift = (16 - (width - 1).leading_zeros()).saturating_sub(4) as u8;
        let low = (1u16 << phase_shift) - 1;
        let tag_shift = used.trailing_zeros().min(12) as u8;
        if used >> tag_shift > 15 {
            return None;
        }
        let mut phases = [0u32; 16];
        let mut tags = [0u32; 16];
        for (i, r) in rows.iter().enumerate() {
            let (start, stop) = (r.begin - origin, r.end - origin);
            if (start | stop) & low != 0 {
                return None;
            }
            let bit = 1u32 << i;
            for lane in &mut phases[(start >> phase_shift) as usize..(stop >> phase_shift) as usize]
            {
                *lane |= bit;
            }
            let req = ((r.required >> tag_shift) & 15) as usize;
            let forb = ((r.forbidden >> tag_shift) & 15) as usize;
            let mut matched = REQ_MASKS[req] & FORB_MASKS[forb];
            while matched != 0 {
                let t = matched.trailing_zeros() as usize;
                matched &= matched - 1;
                tags[t] |= bit;
            }
        }
        Some(Self {
            origin,
            phase_shift,
            tag_shift,
            phases,
            tags,
        })
    }
}

impl Grid {
    fn cook(rows: &[Entry]) -> Option<Self> {
        if rows.len() > 32 || rows.iter().any(|r| r.directions != ALL) {
            return None;
        }
        let Predicates {
            origin,
            phase_shift,
            tag_shift,
            phases,
            tags,
        } = Predicates::cook(rows)?;
        let first = phases.map(|p| tags.map(|t| (p & t).trailing_zeros() as u8));
        Some(Self {
            origin,
            phase_shift,
            tag_shift,
            first,
        })
    }
}

// Pin source and index together. No grid reservation in an unindexed table.
struct Shared<'a> {
    rows: &'a [Entry],
    grid: Option<&'a Grid>,
}

impl<'a> Shared<'a> {
    fn bind(rows: &'a [Entry], cooked: Option<&'a Grid>) -> Self {
        validate(rows);
        let grid = cooked.filter(|g| Grid::cook(rows).as_ref() == Some(*g));
        Self { rows, grid }
    }

    fn select<const COUNT: bool>(&self, s: Sample) -> (Option<usize>, usize) {
        if let Some(grid) = self.grid {
            assert!(s.direction < 9);
            // A phase before the origin becomes a large unsigned value, never a slot.
            let p = (s.phase as usize).wrapping_sub(grid.origin as usize) >> grid.phase_shift;
            let t = (s.tags >> grid.tag_shift) & 15;
            let winner = grid.first.get(p).and_then(|row| {
                let i = row[t as usize];
                (i < 32).then_some(i as usize)
            });
            // Conservatively charge one probe even for an out-of-grid refusal.
            return (winner, COUNT as usize);
        }
        Bound {
            rows: self.rows,
            lanes: None,
        }
        .select::<false, COUNT>(s)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Intersection {
    filters: Predicates,
    directions: [u32; 9],
}

impl Intersection {
    fn cook(rows: &[Entry]) -> Option<Self> {
        Some(Self {
            filters: Predicates::cook(rows)?,
            directions: mask(rows)?,
        })
    }

    #[inline(always)]
    fn select(&self, s: Sample) -> Option<usize> {
        assert!(s.direction < 9);
        let f = &self.filters;
        let p = (s.phase as usize).wrapping_sub(f.origin as usize) >> f.phase_shift;
        let t = ((s.tags >> f.tag_shift) & 15) as usize;
        let eligible = *f.phases.get(p)? & f.tags[t] & self.directions[s.direction as usize];
        (eligible != 0).then_some(eligible.trailing_zeros() as usize)
    }
}

// Lazy-build adaptive selector: serves cold 1..=16 query batches via branchless
// flat scan (zero cook overhead!) and lazily promotes to the 168 B Intersection
// once query count crosses LAZY_REBUILD_THRESHOLD.
struct Adaptive<'a> {
    rows: &'a [Entry],
    index: Option<Intersection>,
    seen: u16,
    tried: bool,
}

impl<'a> Adaptive<'a> {
    fn new(rows: &'a [Entry]) -> Self {
        validate(rows);
        Self {
            rows,
            index: None,
            seen: 0,
            tried: false,
        }
    }

    #[inline(always)]
    fn select(&mut self, s: Sample) -> Option<usize> {
        if let Some(ref idx) = self.index {
            return idx.select(s);
        }
        if !self.tried {
            self.seen = self.seen.saturating_add(1);
            if self.seen >= LAZY_REBUILD_THRESHOLD {
                self.tried = true;
                self.index = Intersection::cook(self.rows);
                if let Some(ref idx) = self.index {
                    return idx.select(s);
                }
            }
        }
        flat(self.rows, s)
    }
}

struct Filtered<'a> {
    rows: &'a [Entry],
    index: Option<&'a Intersection>,
}

impl<'a> Filtered<'a> {
    fn bind(rows: &'a [Entry], cooked: Option<&'a Intersection>) -> Self {
        validate(rows);
        let index = cooked.filter(|v| Intersection::cook(rows).as_ref() == Some(*v));
        Self { rows, index }
    }

    fn select(&self, s: Sample) -> Option<usize> {
        let Some(index) = self.index else {
            return Bound {
                rows: self.rows,
                lanes: None,
            }
            .select::<false, false>(s)
            .0;
        };
        index.select(s)
    }
}

fn library(dense: bool) -> Vec<Entry> {
    // Nine headings, three contextual variations, then a grounded fallback.
    let mut rows = Vec::new();
    for d in 0..9 {
        for (required, forbidden, begin, end) in [(3, 4, 2, 6), (1, 2, 1, 7), (0, 1, 0, 8)] {
            rows.push(Entry {
                directions: if dense { ALL } else { 1 << d },
                required,
                forbidden,
                begin,
                end,
            });
        }
    }
    rows.push(Entry {
        directions: ALL,
        required: 8,
        forbidden: 0,
        begin: 0,
        end: 8,
    });
    rows
}

// Sixteen load, fatigue, ground and rail combinations with varying response
// windows. Outside the windows prefer the rail, then a plant, then free balance.
fn varied() -> Vec<Entry> {
    let mut rows = Vec::new();
    for context in 0..16 {
        let begin = 1 + context % 5;
        rows.push(Entry {
            directions: ALL,
            required: context,
            forbidden: 15 ^ context,
            begin,
            end: begin + 3,
        });
    }
    for state in 0..4 {
        for support in [8, 4, 0] {
            rows.push(Entry {
                directions: ALL,
                required: state | support,
                forbidden: 3 ^ state,
                begin: 0,
                end: 8,
            });
        }
    }
    rows
}

fn corpus() -> Vec<Sample> {
    let mut inputs = Vec::new();
    for direction in 0..9 {
        for tags in 0..16 {
            for phase in 0..=8 {
                inputs.push(Sample {
                    direction,
                    tags,
                    phase,
                });
            }
        }
    }
    let mut seed = 121u32;
    for i in (1..inputs.len()).rev() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        inputs.swap(i, seed as usize % (i + 1));
    }
    inputs
}

fn check(bank: &Bound, samples: &[Sample]) -> (usize, usize, usize) {
    let (mut scalar, mut indexed, mut missing) = (0, 0, 0);
    for s in samples {
        let (winner, count) = bank.select::<false, true>(*s);
        let (actual, probes) = bank.select::<true, true>(*s);
        assert_eq!(actual, winner);
        assert_eq!(winner, bank.select::<false, false>(*s).0);
        assert_eq!(winner, bank.select::<true, false>(*s).0);
        scalar += count;
        indexed += probes;
        missing += winner.is_none() as usize;
    }
    (scalar, indexed, missing)
}

fn check_grid(bank: &Bound, shared: &Shared, samples: &[Sample]) -> usize {
    let mut probes = 0;
    for &s in samples {
        let (expected, count) = bank.select::<false, true>(s);
        let (actual, cost) = shared.select::<true>(s);
        assert_eq!(actual, expected);
        assert_eq!(shared.select::<false>(s).0, expected);
        if shared.grid.is_none() {
            assert_eq!(cost, count);
        }
        probes += cost;
    }
    probes
}

fn grid_controls(inputs: &[Sample]) {
    let mut rows = varied();
    let stale = Grid::cook(&rows).unwrap();
    let fallback = |rows: &[Entry], cooked: Option<&Grid>, samples: &[Sample]| {
        let shared = Shared::bind(rows, cooked);
        assert!(shared.grid.is_none());
        check_grid(&Bound::new(rows, None), &shared, samples);
    };
    fallback(&rows, None, inputs);
    let mut corrupt = stale.clone();
    corrupt.first[0][0] = u8::MAX;
    fallback(&rows, Some(&corrupt), inputs);
    corrupt = stale.clone();
    corrupt.phase_shift = u8::MAX;
    fallback(&rows, Some(&corrupt), inputs);
    rows.swap(0, 1);
    fallback(&rows, Some(&stale), inputs);
    rows[0].directions = 1;
    fallback(&rows, Some(&stale), inputs);

    // A permutation covers every phase and every tag word, not their product.
    let wide: Vec<_> = (0..=u16::MAX)
        .map(|phase| Sample {
            direction: (phase % 9) as u8,
            tags: phase.wrapping_mul(40503),
            phase,
        })
        .collect();
    let mut shifted = varied();
    for r in &mut shifted {
        r.required <<= 12;
        r.forbidden <<= 12;
        r.begin = 57343 + r.begin * 1024;
        r.end = 57343 + r.end * 1024;
    }
    let grid = Grid::cook(&shifted).unwrap();
    let shared = Shared::bind(&shifted, Some(&grid));
    assert!(shared.grid.is_some());
    check_grid(&Bound::new(&shifted, None), &shared, &wide);
    shifted[0].begin += 1; // one unaligned cut
    assert!(Grid::cook(&shifted).is_none());
    fallback(&shifted, Some(&grid), &wide);
    shifted[0].begin -= 1;
    shifted[0].required |= 1; // tags no longer fit one window
    assert!(Grid::cook(&shifted).is_none());
    fallback(&shifted, Some(&grid), &wide);

    // Exercise the final tag-free cell, ordinal 31, and both size boundaries.
    let mut edge = [Entry {
        directions: ALL,
        required: 0,
        forbidden: 0,
        begin: 0,
        end: 15,
    }; 33];
    edge[31].begin = 15;
    edge[31].end = 16;
    for n in 0..=33 {
        let rows = &edge[..n];
        let cooked = Grid::cook(rows);
        let shared = Shared::bind(rows, cooked.as_ref());
        assert_eq!(shared.grid.is_some(), (4..=32).contains(&n));
        check_grid(&Bound::new(rows, None), &shared, inputs);
    }
    let last = Grid::cook(&edge[..32]).unwrap();
    let probe = Sample {
        direction: 8,
        tags: u16::MAX,
        phase: 15,
    };
    assert_eq!(
        Shared::bind(&edge[..32], Some(&last)).select::<true>(probe),
        (Some(31), 1)
    );
    fallback(&edge, Some(&last), &[probe]);
}

const REPEATS: usize = 127;

fn sweep(mut digest: u64, samples: &[Sample], mut select: impl FnMut(Sample) -> Option<usize>) -> u64 {
    for &s in black_box(samples) {
        digest = digest
            .rotate_left(3)
            .wrapping_add(black_box(select(s).unwrap_or(255) as u64));
    }
    digest
}

fn batch(mut replay: impl FnMut(u64) -> u64) -> u64 {
    let mut digest = 1; // the first-hit control returns only zero ordinals
    for _ in 0..REPEATS {
        digest = replay(digest);
    }
    black_box(digest)
}

fn setup_ns<T>(mut build: impl FnMut() -> T) -> f64 {
    let mut elapsed = Vec::new();
    for round in 0..24 {
        let start = Instant::now();
        for _ in 0..REPEATS {
            black_box(build());
        }
        let ns = start.elapsed().as_nanos();
        if round >= 4 {
            elapsed.push(ns);
        }
    }
    elapsed.sort_unstable();
    (elapsed[9] + elapsed[10]) as f64 / (2 * REPEATS) as f64
}

enum Method {
    Scalar,
    Indexed,
    Lookup,
    Flat,
    Intersect,
    AdaptiveSel,
}

fn compare<const REBUILD: bool>(
    bank: &Bound,
    shared: &Shared,
    samples: &[Sample],
    filtered: Option<&Filtered>,
) {
    use Method::*;
    let rows = bank.rows;
    let mut times = [[0; 20]; 6];
    let methods: &[Method] = match (filtered.is_some(), shared.grid.is_some()) {
        (false, false) => &[Scalar, Indexed, AdaptiveSel],
        (false, true) => &[Scalar, Indexed, Lookup, AdaptiveSel],
        (true, false) => &[Scalar, Indexed, Flat, Intersect, AdaptiveSel],
        (true, true) => &[Scalar, Indexed, Lookup, Flat, Intersect, AdaptiveSel],
    };
    let mut warm_adaptive = Adaptive::new(rows);
    for &s in samples.iter().take(LAZY_REBUILD_THRESHOLD as usize) {
        black_box(warm_adaptive.select(s));
    }
    for round in 0..24 {
        let mut digest = [0; 6];
        for j in 0..methods.len() {
            let i = (round + j) % methods.len();
            let start = Instant::now();
            digest[i] = match (REBUILD, &methods[i]) {
                (false, Scalar) => {
                    batch(|d| sweep(d, samples, |s| bank.select::<false, false>(s).0))
                }
                (false, Indexed) => {
                    batch(|d| sweep(d, samples, |s| bank.select::<true, false>(s).0))
                }
                (false, Lookup) => batch(|d| sweep(d, samples, |s| shared.select::<false>(s).0)),
                (false, Flat) => batch(|d| sweep(d, samples, |s| flat(rows, s))),
                (false, Intersect) => {
                    let b = filtered.unwrap();
                    batch(|d| sweep(d, samples, |s| b.select(s)))
                }
                (false, AdaptiveSel) => {
                    batch(|d| sweep(d, samples, |s| warm_adaptive.select(s)))
                }
                (true, Scalar) => batch(|d| {
                    let b = Bound::new(black_box(rows), None);
                    sweep(d, samples, |s| b.select::<false, false>(s).0)
                }),
                (true, Indexed) => batch(|d| {
                    let cooked = mask(black_box(rows));
                    let b = Bound::new(black_box(rows), black_box(cooked));
                    sweep(d, samples, |s| b.select::<true, false>(s).0)
                }),
                (true, Lookup) => batch(|d| {
                    let cooked = Grid::cook(black_box(rows));
                    let b = Shared::bind(black_box(rows), black_box(cooked.as_ref()));
                    sweep(d, samples, |s| b.select::<false>(s).0)
                }),
                (true, Flat) => batch(|d| {
                    let rows = black_box(rows);
                    validate(rows);
                    sweep(d, samples, |s| flat(rows, s))
                }),
                (true, Intersect) => batch(|d| {
                    let cooked = Intersection::cook(black_box(rows));
                    let b = Filtered::bind(black_box(rows), black_box(cooked.as_ref()));
                    sweep(d, samples, |s| b.select(s))
                }),
                (true, AdaptiveSel) => batch(|d| {
                    let mut b = Adaptive::new(black_box(rows));
                    sweep(d, samples, |s| b.select(s))
                }),
            };
            let ns = start.elapsed().as_nanos();
            if round >= 4 {
                times[i][round - 4] = ns;
            }
        }
        assert_ne!(digest[0], 0);
        assert!(digest[..methods.len()].iter().all(|&d| d == digest[0]));
    }
    if filtered.is_some() {
        print!("queries={} ", samples.len());
    }
    print!("ns/query rebuild={REBUILD}");
    for (method, t) in methods.iter().zip(&mut times) {
        let name = match method {
            Scalar => "scalar",
            Indexed => "indexed",
            Lookup => "grid",
            Flat => "flat",
            Intersect => "intersection",
            AdaptiveSel => "adaptive",
        };
        t.sort_unstable();
        let ns = (t[9] + t[10]) as f64 / (2 * REPEATS * samples.len()) as f64;
        print!(" {name}={ns:.2}");
    }
    println!();
}

// Rebuild once per complete corpus. This tests lifecycle overhead with warm
// data, not a hardware cold-cache or streaming benchmark.
fn benchmark(bank: &Bound, shared: &Shared, samples: &[Sample]) {
    compare::<false>(bank, shared, samples, None);
    compare::<true>(bank, shared, samples, None);
    let rows = bank.rows;
    let direct = setup_ns(|| validate(black_box(rows)));
    let cook = setup_ns(|| mask(black_box(rows)));
    let bind = setup_ns(|| Bound::new(black_box(rows), black_box(bank.lanes)));
    print!("ns/table validate={direct:.2} mask_cook={cook:.2} mask_bind={bind:.2}");
    if shared.grid.is_some() {
        let cook = setup_ns(|| Grid::cook(black_box(rows)));
        let bind = setup_ns(|| Shared::bind(black_box(rows), black_box(shared.grid)));
        print!(" grid_cook={cook:.2} grid_bind={bind:.2}");
    }
    println!();
}

fn main() {
    let timing = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [arg] if arg == "--benchmark" => true,
        [arg] if arg == "--intersection" => return benchmark_intersection(&corpus()),
        _ => panic!("expected no arguments, --benchmark or --intersection"),
    };
    let inputs = corpus();
    grid_controls(&inputs);
    if timing {
        use std::mem::{align_of, size_of};
        println!(
            "mask_payload={} optional_inline={} bound={} grid={} align={} grid_bound={} entry={}",
            size_of::<[u32; 9]>(),
            size_of::<Option<[u32; 9]>>(),
            size_of::<Bound>(),
            size_of::<Grid>(),
            align_of::<Grid>(),
            size_of::<Shared>(),
            size_of::<Entry>()
        );
    }
    let mut first = library(true);
    first[0] = Entry {
        directions: ALL,
        required: 0,
        forbidden: 0,
        begin: 0,
        end: 9,
    };
    for (name, rows) in [
        ("dense=false", library(false)),
        ("dense=true", library(true)),
        ("varied", varied()),
        ("first", first),
    ] {
        let bank = Bound::new(&rows, mask(&rows));
        let grid = Grid::cook(&rows);
        let shared = Shared::bind(&rows, grid.as_ref());
        assert_eq!(shared.grid.is_some(), name != "dense=false");
        let (scalar, indexed, missing) = check(&bank, &inputs);
        let probes = check_grid(&bank, &shared, &inputs);
        if name == "varied" {
            for i in 0..rows.len() {
                assert!(inputs
                    .iter()
                    .any(|&s| shared.select::<false>(s).0 == Some(i)));
            }
        }
        print!(
            "{name} queries={} scalar={scalar} indexed={indexed} no_match={missing}",
            inputs.len()
        );
        if grid.is_some() {
            assert_eq!(probes, inputs.len());
            print!(" grid_probes={probes}");
        }
        println!();
        if timing {
            benchmark(&bank, &shared, &inputs);
        }
    }
    // Corrupt, stale, empty, last bit, arbitrary overlap and over-cap controls.
    let mut rows = library(false);
    let mut altered = mask(&rows).unwrap();
    altered[0] ^= 1;
    for lanes in [None, Some(altered), mask(&library(true))] {
        let bad = Bound::new(&rows, lanes);
        assert!(bad.lanes.is_none());
        let (a, b, _) = check(&bad, &inputs);
        assert_eq!(a, b);
    }
    for i in 0..33 {
        if i < rows.len() {
            rows[i].directions = ((i as u16 * 137 + 61) & ALL).max(1);
        } else {
            rows.push(Entry {
                directions: ALL,
                required: 0,
                forbidden: 0,
                begin: 8,
                end: 9,
            });
        }
    }
    for n in 0..=33 {
        let bank = Bound::new(&rows[..n], mask(&rows[..n]));
        assert_eq!(bank.lanes.is_some(), n <= 32);
        check(&bank, &inputs);
    }
    let mut end = vec![
        Entry {
            directions: 1,
            required: 0,
            forbidden: 0,
            begin: 0,
            end: 1
        };
        32
    ];
    end[31].directions = 256;
    let bank = Bound::new(&end, mask(&end));
    assert_eq!(
        bank.select::<true, true>(Sample {
            direction: 8,
            tags: 0,
            phase: 0
        }),
        (Some(31), 1)
    );
    println!("Exact winners and refusals matched. Standalone fixture only.");
}

// A second direct control checks all predicates without a branch between them.
// Validation ensures the two tag predicates are disjoint and begin < end.
fn flat(rows: &[Entry], s: Sample) -> Option<usize> {
    assert!(s.direction < 9);
    rows.iter().position(|r| {
        (r.directions & (1 << s.direction) != 0)
            & (s.tags & (r.required | r.forbidden) == r.required)
            & (s.phase.wrapping_sub(r.begin) < r.end - r.begin)
    })
}

fn overlap() -> Vec<Entry> {
    let mut rows = varied();
    for (i, r) in rows.iter_mut().enumerate() {
        r.directions = ALL ^ (1 << (i % 9));
    }
    rows
}

fn intersection_time<const REBUILD: bool>(rows: &[Entry], samples: &[Sample]) {
    let bank = Bound::new(rows, mask(rows));
    let cooked = Intersection::cook(rows);
    let filtered = Filtered::bind(rows, cooked.as_ref());
    assert!(filtered.index.is_some());
    let grid = Grid::cook(rows);
    let shared = Shared::bind(rows, grid.as_ref());
    for &s in samples {
        let expected = bank.select::<false, false>(s).0;
        assert_eq!(flat(rows, s), expected);
        assert_eq!(bank.select::<true, false>(s).0, expected);
        assert_eq!(filtered.select(s), expected);
        assert_eq!(shared.select::<false>(s).0, expected);
    }
    compare::<REBUILD>(&bank, &shared, samples, Some(&filtered));
}

fn benchmark_intersection(samples: &[Sample]) {
    use std::mem::size_of;
    println!(
        "intersection={} bound={}",
        size_of::<Intersection>(),
        size_of::<Filtered>()
    );
    let skew: Vec<_> = samples
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            if i % 16 == 0 {
                s
            } else {
                Sample {
                    direction: 1,
                    tags: 0,
                    phase: 1,
                }
            }
        })
        .collect();
    for (name, rows, inputs) in [
        ("overlap", overlap(), samples),
        ("selective", library(false), samples),
        ("shared", varied(), samples),
        ("skew", overlap(), &skew),
        ("first", overlap(), &vec![skew[1]; samples.len()]),
    ] {
        let index = Intersection::cook(&rows);
        let cook = setup_ns(|| Intersection::cook(black_box(&rows)));
        let bind = setup_ns(|| Filtered::bind(black_box(&rows), black_box(index.as_ref())));
        println!("{name} ns/table cook={cook:.2} bind={bind:.2}");
        intersection_time::<false>(&rows, inputs);
        if name == "overlap" {
            for n in [1, 16, 64, 256] {
                intersection_time::<true>(&rows, &inputs[..n]);
            }
        }
        intersection_time::<true>(&rows, inputs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_high_tag_bits_and_every_phase() {
        let mut rows = overlap();
        for r in &mut rows {
            r.begin = 57343 + r.begin * 1024;
            r.end = 57343 + r.end * 1024;
            r.required <<= 12;
            r.forbidden <<= 12;
        }
        let cooked = Intersection::cook(&rows).unwrap();
        let bank = Filtered::bind(&rows, Some(&cooked));
        assert!(bank.index.is_some());
        let direct = Bound::new(&rows, None);
        let mut winners = 0u32;
        let mut missed = false;
        for phase in 0..=u16::MAX {
            for bits in 0..16 {
                for direction in 0..9 {
                    let tags = bits << 12 | (phase & 4095);
                    let s = Sample {
                        direction,
                        tags,
                        phase,
                    };
                    let expected = direct.select::<false, false>(s).0;
                    assert_eq!(flat(&rows, s), expected);
                    assert_eq!(bank.select(s), expected);
                    match expected {
                        Some(i) => winners |= 1 << i,
                        None => missed = true,
                    }
                }
            }
        }
        assert!(missed);
        assert_eq!(winners.count_ones() as usize, rows.len());
    }

    #[test]
    fn stale_or_damaged_data_reverts_to_author_order() {
        let mut rows = overlap();
        let cooked = Intersection::cook(&rows).unwrap();
        let samples = corpus();
        let fallback = |rows: &[Entry], index: Option<&Intersection>| {
            let bank = Filtered::bind(rows, index);
            assert!(bank.index.is_none());
            for &s in &samples {
                assert_eq!(bank.select(s), flat(rows, s));
            }
        };
        fallback(&rows, None);
        let mut bad = cooked.clone();
        bad.filters.phase_shift = 255;
        fallback(&rows, Some(&bad));
        bad = cooked.clone();
        bad.filters.tags[0] ^= 1;
        fallback(&rows, Some(&bad));
        bad = cooked.clone();
        bad.filters.phases[0] ^= 1;
        fallback(&rows, Some(&bad));
        bad = cooked.clone();
        bad.directions[8] ^= 1;
        fallback(&rows, Some(&bad));
        rows.swap(0, 1);
        fallback(&rows, Some(&cooked));
        rows[0].required |= 1 << 15;
        fallback(&rows, Some(&cooked));
        rows[0].required &= 15;
        rows[0].end = 33;
        fallback(&rows, Some(&cooked));
    }

    #[test]
    fn eligibility_limits_and_final_ordinal() {
        let mut rows = [Entry {
            directions: 1,
            required: 0,
            forbidden: 0,
            begin: 0,
            end: 16,
        }; 33];
        rows[31].directions = 1 << 8;
        let s = Sample {
            direction: 8,
            phase: 15,
            tags: u16::MAX,
        };
        for n in 0..=33 {
            let cooked = Intersection::cook(&rows[..n]);
            let bank = Filtered::bind(&rows[..n], cooked.as_ref());
            assert_eq!(bank.index.is_some(), (4..=32).contains(&n));
            assert_eq!(bank.select(s), (n >= 32).then_some(31));
        }
    }

    #[test]
    #[should_panic]
    fn a_phase_miss_cannot_hide_an_invalid_heading() {
        let rows = overlap();
        let cooked = Intersection::cook(&rows).unwrap();
        Filtered::bind(&rows, Some(&cooked)).select(Sample {
            direction: 9,
            tags: 0,
            phase: 1024,
        });
    }

    #[test]
    #[should_panic]
    fn even_an_exact_index_cannot_bypass_source_validation() {
        let mut rows = overlap();
        let cooked = Intersection::cook(&rows).unwrap();
        rows[0].directions |= 1 << 9;
        Filtered::bind(&rows, Some(&cooked));
    }

    #[test]
    fn adaptive_lazy_threshold_and_uncookable_parity() {
        let samples = corpus();
        for rows in [overlap(), library(false), library(true), varied()] {
            let mut adaptive = Adaptive::new(&rows);
            assert!(adaptive.index.is_none());
            for (k, &s) in samples.iter().enumerate() {
                assert_eq!(adaptive.select(s), flat(&rows, s));
                if k + 1 < LAZY_REBUILD_THRESHOLD as usize {
                    assert!(adaptive.index.is_none());
                } else {
                    assert!(adaptive.index.is_some());
                }
            }
        }
        // Uncookable table (tag bits span >4 bits) still matches flat with 100% parity.
        let mut uncookable = overlap();
        uncookable[0].required |= 1 << 15;
        let mut adaptive = Adaptive::new(&uncookable);
        for &s in &samples {
            assert_eq!(adaptive.select(s), flat(&uncookable, s));
        }
        assert!(adaptive.tried && adaptive.index.is_none());
    }
}
