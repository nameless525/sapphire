//! Standalone differential and timing probe. See README.md for the input contract.
use std::{array::from_fn, hint::black_box, time::Instant};

type V = [f32; 3];
type Q = [f32; 4]; // inverse relative rotation, xyzw
const ID: Q = [0., 0., 0., 1.];

#[inline]
fn dot(a: V, b: V) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}

// Inlined, optimizable control. Same q, h and d as the specialization.
#[inline]
fn rotate([x, y, z, w]: Q, d: V) -> V {
    let b = [x, y, z];
    let s = w * w - dot(b, b);
    let t = dot(d, b) * 2.;
    let c = [
        y * d[2] - z * d[1],
        z * d[0] - x * d[2],
        x * d[1] - y * d[0],
    ];
    from_fn(|i| (d[i] * s + b[i] * t) + c[i] * (w * 2.))
}

#[inline]
fn full(q: Q, h: f32, d: V) -> u8 {
    let r = rotate(q, d);
    let b = [0. * h, h, 0. * h];
    let a = b.map(|v| -v);
    if dot(a, r) > dot(b, r) { 0 } else { 1 }
}

struct Axis {
    b: V,
    s: f32,
    twice_w: f32,
    h: f32,
}

impl Axis {
    #[inline]
    fn new([x, y, z, w]: Q, h: f32) -> Self {
        let b = [x, y, z];
        Self {
            b,
            s: w * w - dot(b, b),
            twice_w: w * 2.,
            h,
        }
    }

    #[inline]
    fn local_y(&self, d: V) -> f32 {
        let [x, y, z] = self.b;
        let cross_y = z * d[0] - x * d[2];
        (d[1] * self.s + y * (dot(d, self.b) * 2.)) + cross_y * self.twice_w
    }

    #[inline]
    fn index(&self, d: V) -> u8 {
        // For finite local coordinates, a's dot is the negative of b's
        // up to the signs of zero. Keep the rounded product before testing.
        if self.h * self.local_y(d) < 0. { 0 } else { 1 }
    }
}

// Independent step-by-step scalar oracle. Barriers are outside timing.
// PAD models a horizontal SIMD reduction with the fourth product masked to +0.
fn reference<const PAD: bool>(q: Q, h: f32, d: V) -> (f32, u8) {
    fn sum<const PAD: bool>(a: V, b: V) -> f32 {
        let xy = black_box(black_box(a[0] * b[0]) + black_box(a[1] * b[1]));
        let z = black_box(a[2] * b[2]);
        black_box(xy + if PAD { black_box(z + 0.) } else { z })
    }
    let v = [q[0], q[1], q[2]];
    let s = black_box(black_box(q[3] * q[3]) - sum::<PAD>(v, v));
    let t = black_box(sum::<PAD>(d, v) * 2.);
    let u = black_box(q[3] * 2.);
    let mut r = [0.; 3];
    for i in 0..3 {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let cross = black_box(black_box(v[j] * d[k]) - black_box(v[k] * d[j]));
        let first = black_box(black_box(d[i] * s) + black_box(v[i] * t));
        r[i] = black_box(first + black_box(cross * u));
    }
    assert!(r.iter().all(|x| x.is_finite()));
    let z = black_box(0. * h);
    let a = sum::<PAD>([-z, -h, -z], r);
    let b = sum::<PAD>([z, h, z], r);
    (r[1], if a > b { 0 } else { 1 })
}

#[derive(Default)]
struct Counts {
    rows: usize,
    ties: usize,
    negative_zero: usize,
    padded_diff: usize,
    lost_by_sign: usize,
}

impl Counts {
    fn check(&mut self, q: Q, h: f32, d: V) -> (f32, u8) {
        let (y, index) = reference::<false>(q, h, d);
        let axis = Axis::new(q, h);
        let want = (y.to_bits(), index);
        assert_eq!(
            (rotate(q, d)[1].to_bits(), full(q, h, d)),
            want,
            "full {q:?} {h} {d:?}"
        );
        assert_eq!(
            (axis.local_y(d).to_bits(), axis.index(d)),
            want,
            "axis {q:?} {h} {d:?}"
        );
        let (padded, pi) = reference::<true>(q, h, d);
        let canonical = |v: f32| if v == 0. { 0 } else { v.to_bits() };
        assert_eq!((canonical(padded), pi), (canonical(y), index));
        self.rows += 1;
        self.ties += usize::from(h * y == 0.);
        self.negative_zero += usize::from(y.to_bits() == (-0f32).to_bits());
        self.padded_diff += usize::from(padded.to_bits() != y.to_bits());
        self.lost_by_sign += usize::from(h > 0. && y < 0. && index == 1);
        (y, index)
    }
}

struct Rng(u32);
impl Rng {
    fn unit<const N: usize>(&mut self) -> [f32; N] {
        let a: [f32; N] = from_fn(|_| {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0 as i32 as f32 / 2147483648.
        });
        let len = a.iter().map(|x| x * x).sum::<f32>().sqrt();
        a.map(|x| x / len)
    }
}

fn differential() {
    let mut counts = Counts::default();
    for line in include_str!("flips.csv").lines().skip(1) {
        let mut words = line
            .split(',')
            .skip(1)
            .map(|s| f32::from_bits(s.parse().unwrap()));
        let mut read = |_| words.next().unwrap();
        let q: Q = from_fn(&mut read);
        let d: V = from_fn(&mut read);
        let [old_y, new_y, old_end, new_end] = from_fn(read);
        assert!(words.next().is_none());
        let h = new_end.abs();
        let (y, index) = counts.check(q, h, d);
        assert_eq!(y.to_bits(), new_y.to_bits());
        assert_eq!([-h, h][index as usize], new_end);
        assert_eq!(old_end, -new_end);
        // Negative control only. Reproduce the NEON fused cross subtraction.
        let [x, b, z, w] = q;
        let v = [x, b, z];
        let fused = (-x).mul_add(d[2], z * d[0]);
        let raw = (d[1] * (w * w - dot(v, v)) + b * (dot(d, v) * 2.)) + fused * (w * 2.);
        assert_eq!(raw.to_bits(), old_y.to_bits());
        assert_eq!(if -h * raw > h * raw { -h } else { h }, old_end);
    }
    assert_eq!((counts.rows, counts.ties), (61, 29));
    let tiny = f32::from_bits(1);
    assert_eq!(counts.check(ID, 0.001, [1., -tiny, 0.]), (-tiny, 1));
    assert_eq!(counts.check(ID, 1., [1., -tiny, 0.]), (-tiny, 0));
    let values = [
        0.,
        -0.,
        tiny,
        -tiny,
        f32::MIN_POSITIVE,
        -f32::MIN_POSITIVE,
        1.,
        -1.,
    ];
    for q in [
        ID,
        [0., 1., 0., 0.],
        [0.5; 4],
        [0.5, -0.5, 0.5, -0.5],
        [0.; 4],
    ] {
        for h in [0., -0., tiny, -tiny, 0.001, -0.001, 0.45, 1., -1., f32::MAX] {
            for x in values {
                for y in values {
                    for z in values {
                        counts.check(q, h, [x, y, z]);
                    }
                }
            }
        }
    }
    let mut rng = Rng(0x7117_efcd);
    for _ in 0..100_000 {
        let q = rng.unit();
        let d = rng.unit();
        counts.check(q, 0.45, d);
        // Solve for cancellation on the strongest axis in f64. Probe the
        // nearest binary32 direction and both of its one-ULP neighbors.
        let [x, y, z, w] = q.map(f64::from);
        let row = [
            2. * (x * y + z * w),
            w * w - x * x + y * y - z * z,
            2. * (y * z - x * w),
        ];
        let i = (0..3)
            .max_by(|&i, &j| row[i].abs().total_cmp(&row[j].abs()))
            .unwrap();
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let root = (-(row[j] * d[j] as f64 + row[k] * d[k] as f64) / row[i]) as f32;
        for a in [root.next_down(), root, root.next_up()] {
            let mut probe = d;
            probe[i] = a;
            counts.check(q, 0.001, probe);
        }
    }
    println!(
        "rows={} ties={} negative_zero_y={} padded_y_bit_diffs={} sign_only_errors_positive_h={}",
        counts.rows, counts.ties, counts.negative_zero, counts.padded_diff, counts.lost_by_sign
    );
}

// The first direction is fixed. Each decision selects the next input within
// this pose, keeping the chain serial without timing a simplex implementation.
struct Batch<const N: usize> {
    q: Q,
    h: f32,
    pairs: [[V; 2]; N],
}

#[inline(never)]
fn scan<const N: usize, const AXIS: bool>(input: &[Batch<N>], output: &mut [[u8; N]]) {
    for (batch, out) in input.iter().zip(output) {
        let axis = if AXIS {
            Some(Axis::new(batch.q, batch.h))
        } else {
            None
        };
        let mut prev = 0;
        for (pair, slot) in batch.pairs.iter().zip(out) {
            let d = pair[prev as usize];
            prev = match &axis {
                Some(cache) => cache.index(d),
                None => full(batch.q, batch.h, d),
            };
            *slot = prev;
        }
    }
}

fn bench<const N: usize>() {
    const SIZE: usize = 16384;
    const REPS: usize = 256;
    let mut rng = Rng(0x2087_5ca1);
    let input: Vec<Batch<N>> = (0..SIZE / N)
        .map(|i| Batch {
            q: rng.unit(),
            h: [0.001, 0.25, 0.45, 1.][i % 4],
            pairs: from_fn(|_| [rng.unit(), rng.unit()]),
        })
        .collect();
    let expected: Vec<[u8; N]> = input
        .iter()
        .map(|b| {
            let mut prev = 0;
            from_fn(|i| {
                prev = reference::<false>(b.q, b.h, b.pairs[i][prev as usize]).1;
                prev
            })
        })
        .collect();
    let mut output = vec![[2; N]; input.len()];
    let mut run = |axis: bool, reps: usize| {
        output.fill([2; N]);
        let start = Instant::now();
        for _ in 0..reps {
            if axis {
                scan::<N, true>(black_box(&input), &mut output);
            } else {
                scan::<N, false>(black_box(&input), &mut output);
            }
            black_box(&output);
        }
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(output, expected);
        elapsed
    };
    run(false, 16);
    run(true, 16);
    for i in 0..12 {
        let first = run(i % 2 == 1, REPS);
        let second = run(i % 2 == 0, REPS);
        let (full, axis) = if i % 2 == 0 {
            (first, second)
        } else {
            (second, first)
        };
        println!("{N},{i},{},{full},{axis}", SIZE * REPS);
    }
}

fn main() {
    differential();
    if std::env::args().nth(1).as_deref() == Some("--bench") {
        println!("directions_per_pose,pair,decisions,full_ns,axis_ns");
        bench::<1>();
        bench::<4>();
        bench::<16>();
        bench::<64>();
    }
}
