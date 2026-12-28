#![forbid(unsafe_code)]
//! Offline CLI. The standard library, data sets and timers live outside lib.rs.
use life_time::{Band, Pattern, Query, Segment, Stop, FULL};
use std::hint::black_box;
use std::time::Instant;

mod scalar;
use scalar::Scalar;

fn project_line(line: &str) -> Option<()> {
    // Decimal interchange for fixture authors, not an engine wire format.
    let mut words = line.split_ascii_whitespace();
    let mut next = || words.next()?.parse::<u64>().ok();
    let mut q = Query {
        origin: next()?,
        now: next()?,
        through: next()?,
        q: [0; 7],
    };
    for x in &mut q.q {
        *x = next()?.try_into().ok()?;
    }
    let mut bands = [Band::ALL; 7];
    for b in &mut bands {
        b.lo = next()?.try_into().ok()?;
        b.hi = next()?.try_into().ok()?;
    }
    let mut spans = Vec::new();
    while let Some(duration) = words.next() {
        let mut rate = [0; 7];
        for r in &mut rate {
            *r = words.next()?.parse().ok()?;
        }
        spans.push(Segment {
            seconds: duration.parse().ok()?,
            rate,
        });
    }
    let p = Pattern::new(&spans, bands).ok()?;
    let (s, w) = p.project(&p.prepare(), q).ok()?;
    println!(
        r#"{{"at":{},"hit":{},"q":{:?},"visits":{},"skipped":{}}}"#,
        s.at, s.hit, s.q, w.visits, w.skipped_periods
    );
    Some(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Shared,
    Staggered,
    Crew,
    Short,
    Direct,
    OneCycle,
    Immediate,
    Drift,
    Private,
}

struct Case {
    name: &'static str,
    scenario: Scenario,
    rows: usize,
    group: usize,
}

const fn case(name: &'static str, scenario: Scenario, rows: usize, group: usize) -> Case {
    Case {
        name,
        scenario,
        rows,
        group,
    }
}

const CASES: [Case; 12] = [
    case("night-25k", Scenario::Shared, 25_000, 25_000),
    case("staggered-100k", Scenario::Staggered, 100_000, 100_000),
    case("mh-99-runs", Scenario::Crew, 99, 99),
    case("183-seconds", Scenario::Short, 25_000, 25_000),
    case("183-direct", Scenario::Direct, 25_000, 25_000),
    case("one-period", Scenario::OneCycle, 25_000, 25_000),
    case("immediate", Scenario::Immediate, 25_000, 25_000),
    case("replace-64", Scenario::Private, 25_000, 64),
    case("replace-each", Scenario::Private, 25_000, 1),
    case("replace-short", Scenario::Short, 25_000, 1),
    case("replace-direct", Scenario::Direct, 25_000, 1),
    case("late-drift", Scenario::Drift, 64, 64),
];

const NIGHT: [Segment; 3] = [
    Segment {
        seconds: 2_700,
        rate: [-1, 2, 0, 0, 1, 0, 0],
    },
    Segment {
        seconds: 1_800,
        rate: [0, 1, -1, 0, 0, 0, 1],
    },
    Segment {
        seconds: 900,
        rate: [-1, -1, 0, -1, -1, 0, -1],
    },
];
const DRIFT: [Segment; 2] = [
    Segment {
        seconds: 1,
        rate: [-19; 7],
    },
    Segment {
        seconds: 1,
        rate: [18; 7],
    },
];
const BANDS: [Band; 7] = [
    Band { lo: 4097, hi: FULL },
    Band { lo: 1025, hi: FULL },
    Band { lo: 1, hi: FULL },
    Band::ALL,
    Band::ALL,
    Band::ALL,
    Band::ALL,
];
const BED: u64 = 49_709 * 86_400 + 20 * 3600 + 15 * 60;

impl Case {
    fn batches(&self) -> usize {
        if self.scenario == Scenario::Crew {
            128
        } else {
            1
        }
    }

    fn row(&self, i: usize) -> Query {
        let n = (i as u32).wrapping_mul(0x9e37_79b9);
        let now = BED
            + if self.scenario == Scenario::Crew {
                (i % 4) as u64 * 60
            } else {
                0
            };
        let mut row = Query {
            now,
            origin: now,
            through: now + 43_200,
            q: [
                9_000 + (n % 50_000) as u16,
                12_000,
                25_123,
                35_000,
                52_331,
                34_001,
                64_301,
            ],
        };
        match self.scenario {
            Scenario::Staggered => row.origin -= u64::from(n % 5400),
            Scenario::Crew => row.q[0] = 36_000 + (n % 20_000) as u16,
            Scenario::Short | Scenario::Direct => row.through = now + 183,
            Scenario::OneCycle => row.through = now + 5400,
            Scenario::Immediate => row.q[0] = 4097,
            Scenario::Drift => {
                row.through = now + 2 * 131_072;
                row.q = [32_000 + i as u16; 7];
            }
            _ => {}
        }
        row
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Counts {
    visits: u64,
    periods: u64,
    checks: u64,
}

fn run<const FAST: bool>(case: &Case, rows: &[Query], dst: &mut [Stop]) -> Counts {
    let mut counts = Counts::default();
    for (g, (inputs, outputs)) in rows
        .chunks(case.group)
        .zip(dst.chunks_mut(case.group))
        .enumerate()
    {
        let mut rates = NIGHT;
        rates[0].rate[0] -= (g % 2) as i16;
        let (raw, bands) = if case.scenario == Scenario::Drift {
            (
                &DRIFT[..],
                [Band {
                    lo: 100,
                    hi: 64_900,
                }; 7],
            )
        } else {
            (&rates[..], BANDS)
        };
        let (raw, bands) = black_box((raw, bands));
        if FAST {
            let p = Pattern::new(raw, bands).unwrap();
            let plan = (case.scenario != Scenario::Direct).then(|| p.prepare());
            for (out, &row) in outputs.iter_mut().zip(inputs) {
                let (stop, work) = match &plan {
                    Some(index) => p.project(index, row),
                    None => p.direct(row),
                }
                .unwrap();
                *out = stop;
                counts.visits += work.visits as u64;
                counts.periods += work.skipped_periods;
                counts.checks += u64::from(work.checked_period);
            }
        } else {
            let scalar = Scalar::new(raw, bands);
            for (out, &row) in outputs.iter_mut().zip(inputs) {
                let (stop, visits) = scalar.project(row);
                *out = stop;
                counts.visits += visits as u64;
            }
        }
    }
    counts
}

// Standalone MH audit. The timed arms each perform 99 homogeneous run
// projections. Expand every ID independently here, outside their timings.
fn audit_runs(case: &Case, output: &[Stop]) -> usize {
    let scalar = Scalar::new(&NIGHT, BANDS);
    let mut count = 0;
    let mut wave = [0; 4];
    for (first, population, start) in [(1_u32, 25_000, 0), (1 << 31, 75_000, 25)] {
        for id in first..first + population {
            let run = start + ((id - first) / 1024) as usize;
            let input = case.row(run);
            let (expected, _) = scalar.project(input);
            assert_eq!(output[run], expected, "citizen {id}");
            assert_eq!(expected.hit, 0);
            assert_eq!(expected.at, input.through);
            if (id - first) % 1024 == 0 {
                wave[run % 4] += 1;
            }
            count += 1;
        }
    }
    assert_eq!(wave, [25, 25, 25, 24]);
    count
}

fn measure<const FAST: bool>(
    case: &Case,
    input: &[Query],
    dst: &mut [Stop],
    counts: &Counts,
) -> u128 {
    let mut actual = Counts::default();
    let begin = Instant::now();
    for _ in 0..case.batches() {
        actual = run::<FAST>(black_box(case), black_box(input), black_box(dst));
        black_box(&dst);
        black_box(&actual);
    }
    let ns = begin.elapsed().as_nanos();
    assert_eq!(&actual, counts);
    ns
}

fn benchmark(case: &Case, trials: usize) {
    let rows: Vec<_> = (0..case.rows).map(|i| case.row(i)).collect();
    let mut a = vec![
        Stop {
            at: 0,
            q: [0; 7],
            hit: 0
        };
        case.rows
    ];
    let mut b = a.clone();
    let old = run::<false>(case, &rows, &mut a);
    let new = run::<true>(case, &rows, &mut b);
    assert_eq!(a, b);
    let citizens = if case.scenario == Scenario::Crew {
        audit_runs(case, &b)
    } else {
        case.rows
    };
    let hits = b.iter().filter(|s| s.hit != 0).count();
    // Output checksum for repeatability only. The equality test compares every field.
    let mut digest = 0xcbf29ce484222325_u64;
    for s in &b {
        for byte in
            s.at.to_le_bytes()
                .into_iter()
                .chain([s.hit])
                .chain(s.q.iter().flat_map(|x| x.to_le_bytes()))
        {
            digest ^= u64::from(byte);
            digest = digest.wrapping_mul(0x100000001b3);
        }
    }
    let mut pairs = Vec::new();
    for i in 0..trials {
        let (x, y);
        if i % 2 == 0 {
            x = measure::<false>(case, &rows, &mut a, &old);
            y = measure::<true>(case, &rows, &mut b, &new);
        } else {
            y = measure::<true>(case, &rows, &mut b, &new);
            x = measure::<false>(case, &rows, &mut a, &old);
        }
        assert_eq!(a, b);
        pairs.push([x, y]);
    }
    let validations = (case.rows + case.group - 1) / case.group;
    println!(
        concat!(
            r#"{{"case":"{}","citizens":{},"queries":{},"validations":{},"builds":{},"hits":{},"#,
            r#""scalar_visits":{},"visits":{},"checks":{},"skipped":{},"digest":"{:016x}","batches":{},"pairs_ns":{:?}}}"#
        ),
        case.name,
        citizens,
        case.rows,
        validations,
        if case.scenario == Scenario::Direct {
            0
        } else {
            validations
        },
        hits,
        old.visits,
        new.visits,
        new.checks,
        new.periods,
        digest,
        case.batches(),
        pairs
    );
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--project") if args.len() == 1 => {
            for line in std::io::stdin().lines() {
                if line.ok().and_then(|s| project_line(&s)).is_none() {
                    eprintln!("invalid projection");
                    std::process::exit(2);
                }
            }
        }
        Some("--check") if args.len() == 1 => {
            for case in &CASES {
                benchmark(case, 0);
            }
        }
        Some("--bench") if args.len() == 1 => {
            for case in &CASES {
                benchmark(case, 12);
            }
        }
        _ => {
            eprintln!("usage: life_time --project | --check | --bench");
            std::process::exit(2);
        }
    }
}
