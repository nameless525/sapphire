//! Read-only AK16 sweep. Build recovery.rs with --edition=2021 -O --test.
//! AK16_BENCHMARK_ROWS=complete ./recovery-tests --exact recovery_view::complete_read --nocapture
//! Pinned input. All arms validate, construct, read every field and drop scratch.
//! No retained rows, formatting, engine integration or timing thresholds.

use super::*;
use std::{hint::black_box, mem::size_of, time::Instant};

struct View<'a> {
    source: &'a Case,
    phases: Vec<Time>,
}

impl<'a> View<'a> {
    fn capture(c: &'a Case) -> Option<Self> {
        c.validate();
        if !can_roll(c) {
            return None;
        }
        Some(Self::validated(c))
    }

    fn validated(c: &'a Case) -> Self {
        let mut phases = Vec::with_capacity(c.count + 1);
        let mut phase = c.root.phase;
        phases.push(phase);
        for step in &c.steps {
            phase += step.delta();
            phases.push(phase);
        }
        Self { source: c, phases }
    }

    fn boundaries(&self, press: usize, axis: usize) -> impl Iterator<Item = State> + '_ {
        let c = self.source;
        let root = c.root;
        let (before, after) = self.phases.split_at(press + 1);
        // No prior press or pending intent. The single press either spends its
        // credit immediately or has none. Only phase can change afterwards.
        let start = State {
            phase: before[press],
            ..root
        };
        let post = c.advance(start, press, true, c.headings(press)[axis]);
        before
            .iter()
            .map(move |&phase| State { phase, ..root })
            .chain(after.iter().map(move |&phase| State { phase, ..post }))
    }
}

// Every state contributes both halves of each clock, both flags, the option
// tag and all stamp fields. The sum within a row is order insensitive.
// Independent iterator equality checks exact order, lengths and values.
fn clock_word(t: Time) -> u64 {
    t as u64 ^ ((t >> 64) as u64).rotate_left(23)
}

fn read(row: impl Iterator<Item = State>) -> u64 {
    row.fold(0u64, |sum, s| {
        let flags = u64::from(s.credit) | (u64::from(s.queued) << 1);
        let stamp = s.accepted.map_or(0, |(p, t, d)| {
            4 ^ ((d as u64) << 3) ^ (p as u64).rotate_left(13) ^ clock_word(t).rotate_left(27)
        });
        let word = clock_word(s.phase) ^ clock_word(s.expires).rotate_left(7) ^ flags ^ stamp;
        sum.wrapping_add(word)
    })
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Sweep {
    rows: usize,
    checksum: u64,
}

impl Sweep {
    fn push(&mut self, p: usize, a: usize, row: impl Iterator<Item = State>) {
        assert_eq!((p, a), (self.rows / 9, self.rows % 9));
        self.checksum = self
            .checksum
            .rotate_left(11)
            .wrapping_add(black_box(read(row)));
        self.rows += 1;
    }
}

fn rolling(c: &Case) -> Sweep {
    c.validate();
    assert!(can_roll(c));
    let mut result = Sweep::default();
    roll(c, |p, a, row| {
        result.push(p, a, row.iter().copied());
        Ok(())
    })
    .unwrap();
    result
}

fn scan<R: Iterator<Item = State>>(c: &Case, row: impl Fn(usize, usize) -> R) -> Sweep {
    let mut result = Sweep::default();
    for p in 0..c.count {
        for a in 0..9 {
            result.push(p, a, row(p, a));
        }
    }
    result
}

fn archived(c: &Case) -> Sweep {
    let book = Archive::capture(c);
    scan(c, |p, a| book.boundaries(p, a))
}

fn viewed(c: &Case) -> Sweep {
    let view = View::capture(c).unwrap();
    scan(c, |p, a| view.boundaries(p, a))
}

// Select before allocating scratch. An ineligible sweep still returns None.
// All arithmetic through the last boundary is covered by Case::validate.
enum Packed<'a> {
    Wide(View<'a>),
    Small(&'a Case, Vec<u16>),
    Uniform(&'a Case, Time),
}

impl<'a> Packed<'a> {
    fn capture(c: &'a Case) -> Option<Self> {
        c.validate();
        if !can_roll(c) {
            return None;
        }
        let step = c.steps[0].delta();
        if c.steps.iter().all(|s| s.delta() == step)
            && c.root.phase >> 64 == (c.root.phase + step * c.count as Time) >> 64
        {
            return Some(Self::Uniform(c, step));
        }
        let span: Time = c.steps.iter().map(|s| s.delta()).sum();
        if span > Time::from(u16::MAX) {
            return Some(Self::Wide(View::validated(c)));
        }
        let mut offsets = Vec::with_capacity(c.count + 1);
        offsets.push(0);
        let mut value = 0u16;
        for s in &c.steps {
            // Positive deltas with a checked total imply every prefix fits.
            value += s.delta() as u16;
            offsets.push(value);
        }
        Some(Self::Small(c, offsets))
    }

    fn payload(&self) -> usize {
        match self {
            Self::Wide(v) => v.phases.len() * size_of::<Time>(),
            Self::Small(_, v) => v.len() * size_of::<u16>(),
            Self::Uniform(..) => 0,
        }
    }
}

fn narrow<'a>(
    c: &'a Case,
    offsets: &'a [u16],
    p: usize,
    a: usize,
) -> impl Iterator<Item = State> + 'a {
    let root = c.root;
    let base = root.phase;
    let (before, after) = offsets.split_at(p + 1);
    let hi = base & !Time::from(u64::MAX);
    // An interval crossing the low-word boundary still fits in offsets.
    // Use full-width addition on that interval to propagate the carry.
    let carry = (base as u64)
        .checked_add(u64::from(offsets[c.count]))
        .is_none();
    let phase = move |d: u16| {
        if carry {
            base + Time::from(d)
        } else {
            hi | Time::from(base as u64 + u64::from(d))
        }
    };
    let start = State {
        phase: base + Time::from(before[p]),
        ..root
    };
    let post = c.advance(start, p, true, c.headings(p)[a]);
    before
        .iter()
        .map(move |&d| State {
            phase: phase(d),
            ..root
        })
        .chain(after.iter().map(move |&d| State {
            phase: phase(d),
            ..post
        }))
}

fn segment(template: State, n: usize, step: Time) -> impl Iterator<Item = State> {
    let hi = template.phase & !Time::from(u64::MAX);
    let low = template.phase as u64;
    // The prefix and suffix each contain at most count boundaries.
    // Distance advances at most to the validated span. Never add a step
    // past the final phase, even when its low word is u64::MAX.
    (0..n).scan(0u64, move |distance, _| {
        let phase = hi | Time::from(low + *distance);
        *distance += step as u64;
        Some(State { phase, ..template })
    })
}

fn progression(c: &Case, step: Time, p: usize, a: usize) -> impl Iterator<Item = State> + '_ {
    let root = c.root;
    let start = State {
        phase: root.phase + p as Time * step,
        ..root
    };
    let post = c.advance(start, p, true, c.headings(p)[a]);
    segment(root, p + 1, step).chain(segment(post, c.count - p, step))
}

fn phases(c: &Case) -> Sweep {
    match Packed::capture(c).unwrap() {
        Packed::Wide(v) => scan(c, |p, a| v.boundaries(p, a)),
        Packed::Small(c, v) => scan(c, |p, a| narrow(c, &v, p, a)),
        Packed::Uniform(c, step) => scan(c, |p, a| progression(c, step, p, a)),
    }
}

fn check_thresholds() {
    let u = 1 << 70;
    for span in [65534i128, 65535, 65536, 65537, 1 << 65] {
        let mut c = Case::new("limit", u, vec![Step::Carry(1), Step::Carry(span - 1)], 2);
        c.root.phase = 4 * u - 2;
        let candidate = Packed::capture(&c).unwrap();
        if span <= 65535 {
            assert!(matches!(candidate, Packed::Small(..)));
        } else {
            assert!(matches!(candidate, Packed::Wide(..)));
        }
        verify_all(&c);
        c.root.phase = Time::MAX - 2 * u - span;
        c.root.credit = false;
        verify_all(&c);
    }
    for step in [Time::from(u64::MAX), 1 << 64] {
        let mut c = Case::new("single", u, vec![Step::Carry(step)], 1);
        c.root.phase = 3 * u;
        assert_eq!(
            matches!(Packed::capture(&c), Some(Packed::Uniform(..))),
            step < (1 << 64)
        );
        verify_all(&c);
    }
    // Upper words nonzero. End exactly at the low-word maximum, then
    // cross it by one. Exercise both possible nonuniform representations.
    for step in [1, 1 << 32] {
        let mut c = Case::new("carry", u, vec![Step::Carry(step); 3], 3);
        c.root.phase = 4 * u - 1 - 3 * step;
        assert!(matches!(Packed::capture(&c), Some(Packed::Uniform(..))));
        verify_all(&c);
        assert_eq!(progression(&c, step, 0, 8).nth(3).unwrap().phase, 4 * u - 1);
        c.root.phase += 1;
        assert!(!matches!(Packed::capture(&c), Some(Packed::Uniform(..))));
        verify_all(&c);
    }
}

fn verify_all(c: &Case) -> Sweep {
    let book = Archive::capture(c);
    let view = View::capture(c).unwrap();
    let compact = Packed::capture(c).unwrap();
    let mut result = Sweep::default();
    roll(c, |p, a, row| {
        assert_eq!(row.len(), c.steps.len() + 1);
        assert!(row.iter().copied().eq(book.boundaries(p, a)));
        assert!(row.iter().copied().eq(view.boundaries(p, a)));
        assert!(match &compact {
            Packed::Wide(v) => row.iter().copied().eq(v.boundaries(p, a)),
            Packed::Small(c, v) => row.iter().copied().eq(narrow(c, v, p, a)),
            Packed::Uniform(c, step) => row.iter().copied().eq(progression(c, *step, p, a)),
        });
        result.push(p, a, row.iter().copied());
        Ok(())
    })
    .unwrap();
    assert_eq!(phases(c), result);
    assert_eq!(result.rows, 9 * c.count);
    assert_eq!(rolling(c), result);
    assert_eq!(archived(c), result);
    assert_eq!(viewed(c), result);
    result
}

#[test]
fn guard_and_mismatch() {
    check_thresholds();
    for c in cases(true).into_iter().chain(adversarial()) {
        if c.name == "all_hit" {
            verify_all(&c);
        } else {
            assert!(Packed::capture(&c).is_none());
            assert!(View::capture(&c).is_none(), "{}", c.name);
        }
    }

    let u = 10i128.pow(30);
    let mut c = Case::new(
        "uneven",
        u,
        vec![Step::Carry(1), Step::Carry(u), Step::Carry(2 * u)],
        3,
    );
    c.root.phase = 3 * u - 1;
    assert!(Packed::capture(&c).is_none());
    assert!(View::capture(&c).is_none());
    c.root.phase = 5 * u - 2; // Final press one unit below the exclusive end.
    c.root.expires = 3 * u;
    verify_all(&c);
    c.root.phase += 1;
    assert!(Packed::capture(&c).is_none());
    assert!(View::capture(&c).is_none());
    c.root.phase -= 1;
    c.count -= 1;
    assert!(Packed::capture(&c).is_none());
    assert!(View::capture(&c).is_none());
    c.count += 1;
    c.tracks = Some(vec![AXES, AXES, [0; 9]]);
    assert!(Packed::capture(&c).is_none());
    assert!(View::capture(&c).is_none());
    c.root.credit = false;
    verify_all(&c);
    for step in [Step::Hold, Step::Zero, Step::Carry(0)] {
        c.steps[2] = step;
        assert!(Packed::capture(&c).is_none());
        assert!(View::capture(&c).is_none());
    }

    let old = hit_case(Some(0));
    let mut live = hit_case(Some(0));
    live.tracks.as_mut().unwrap()[63].swap(7, 8);
    let book = Archive::capture(&old);
    let view = View::capture(&live).unwrap();
    assert!(!view.boundaries(63, 8).eq(book.boundaries(63, 8)));
    assert!(view.boundaries(63, 8).eq(book.boundaries(63, 7)));
    assert!(!view.boundaries(63, 8).take(64).eq(book.boundaries(63, 7)));
    assert_ne!(verify_all(&old), verify_all(&live));

    // A one-field corruption must also reach the timed consumer. Exercise the
    // upper clock words even though the measured inputs use small ticks.
    let s = view.boundaries(63, 8).last().unwrap();
    let (p, t, d) = s.accepted.unwrap();
    let high = 1 << 100;
    let digest = |s| read(std::iter::once(s));
    for changed in [
        State {
            phase: s.phase + high,
            ..s
        },
        State {
            expires: s.expires + high,
            ..s
        },
        State {
            credit: !s.credit,
            ..s
        },
        State {
            queued: !s.queued,
            ..s
        },
        State {
            accepted: None,
            ..s
        },
        State {
            accepted: Some((p - 1, t, d)),
            ..s
        },
        State {
            accepted: Some((p, t + high, d)),
            ..s
        },
        State {
            accepted: Some((p, t, d ^ 1)),
            ..s
        },
    ] {
        assert_ne!(digest(s), digest(changed));
    }
}

#[test]
fn complete_read() {
    for (n, credit, uneven, repeats) in [
        (64, true, false, 128),
        (1024, true, false, 1),
        (1024, false, false, 1),
        (1024, true, true, 1),
    ] {
        let u = n as Time;
        let mut c = Case::new("complete", u, vec![Step::Carry(2); n], n);
        c.root.phase = 3 * u;
        c.root.credit = credit;
        if uneven {
            c.root.phase += 1;
            c.root.expires = 3 * u;
            for (i, step) in c.steps.iter_mut().enumerate() {
                *step = Step::Carry(1 + (i % 3) as Time);
            }
        }
        c.tracks = Some(
            (0..n)
                .map(|i| AXES.map(|a| ((a as usize + 2 * i + 1) % 9) as u8))
                .collect(),
        );
        let expected = verify_all(&c);
        let repr = Packed::capture(&c).unwrap();
        let bytes = repr.payload();
        assert_eq!(
            bytes,
            if uneven {
                (n + 1) * size_of::<u16>()
            } else {
                0
            }
        );
        drop(repr);
        if std::env::var("AK16_BENCHMARK_ROWS").as_deref() != Ok("complete") {
            continue;
        }

        let methods: [fn(&Case) -> Sweep; 4] = [rolling, archived, viewed, phases];
        // Logical scratch elements only. Exclude pinned input, allocator,
        // headers and stack locals in all arms. This is not a process peak.
        let wide = (n + 1) * size_of::<Time>();
        let payload = [
            (n + 1) * size_of::<State>(),
            wide + n * size_of::<Record>(),
            wide,
            bytes,
        ];
        // Warm each arm twice, then visit all 24 orders once each.
        let mut times = [[0; 24]; 4];
        let orders = [
            [0, 1, 2, 3],
            [0, 1, 3, 2],
            [0, 2, 1, 3],
            [0, 2, 3, 1],
            [0, 3, 1, 2],
            [0, 3, 2, 1],
            [1, 0, 2, 3],
            [1, 0, 3, 2],
            [1, 2, 0, 3],
            [1, 2, 3, 0],
            [1, 3, 0, 2],
            [1, 3, 2, 0],
            [2, 0, 1, 3],
            [2, 0, 3, 1],
            [2, 1, 0, 3],
            [2, 1, 3, 0],
            [2, 3, 0, 1],
            [2, 3, 1, 0],
            [3, 0, 1, 2],
            [3, 0, 2, 1],
            [3, 1, 0, 2],
            [3, 1, 2, 0],
            [3, 2, 0, 1],
            [3, 2, 1, 0],
        ];
        for batch in 0..26 {
            for arm in orders[batch % orders.len()] {
                let run = methods[arm];
                let start = Instant::now();
                for _ in 0..repeats {
                    assert_eq!(black_box(run(black_box(&c))), expected);
                }
                if batch >= 2 {
                    times[arm][batch - 2] = start.elapsed().as_nanos() / repeats;
                }
            }
        }
        println!(
            "positions={n} credit={credit} uneven={uneven} observations={} checksum={}",
            expected.rows * (n + 1),
            expected.checksum
        );
        for (i, method) in ["rolling", "archive", "view", "phases"].iter().enumerate() {
            let mut t = times[i];
            t.sort_unstable();
            println!(
                "{method} payload_bytes={} median_ns={} samples_ns={:?}",
                payload[i],
                (t[11] + t[12]) / 2,
                times[i]
            );
        }
    }
}
