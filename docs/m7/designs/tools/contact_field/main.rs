#![forbid(unsafe_code)]
//! Host driver only. The fixed-work library has no std or allocator dependency.

use contact_field::*;
use std::{
    hint::black_box,
    io::{self, BufRead},
    time::Instant,
};

fn check_field(layer: &Layer, q: &Query) -> Result<Sample, Failure> {
    let result = sample::<false>(layer, q);
    assert_eq!(result, sample::<true>(layer, q));
    result
}

fn check_arc(s: &Sweep, expected: u64, available: u8) -> Result<Proof, Failure> {
    let result = sweep::<false>(s, expected, available);
    assert_eq!(result, sweep::<true>(s, expected, available));
    result
}

// Host diagnostic of D4's two-clamp metric for a signed diagonal map. Decision
// and all advancement work finish in the integer library before conversion.
fn metric(hit: Sample, q: Query) -> [f64; 4] {
    let scale = q.scale_q12.map(|s| f64::from(s) / 4096.);
    let sigma = 1. / scale.map(f64::abs).into_iter().fold(0., f64::max);
    let v: [f64; 3] = core::array::from_fn(|i| (hit.g_num[i] as f64 / hit.g_den as f64) / scale[i]);
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let d = hit.d_um_num as f64 / D_DEN as f64;
    let magnitude = (d.abs() / len.max(sigma * 0.5)).min(d.abs() / sigma);
    [magnitude.copysign(d), v[0] / len, v[1] / len, v[2] / len]
}

// A line of checked decimal integers per test. F corners are x-fast and S
// control points are xyz triples. A dash for the margin means no certificate.
fn probe(line: &str) {
    let mut row = line.split_ascii_whitespace();
    macro_rules! read {
        () => {
            row.next()
                .expect("missing input")
                .parse()
                .expect("invalid input")
        };
    }
    macro_rules! array {
        () => {
            core::array::from_fn(|_| read!())
        };
    }
    match row.next() {
        Some("F") => {
            let revision = read!();
            let expected_revision = read!();
            let lo = array!();
            let hi = array!();
            let p_q8: [u16; 3] = array!();
            let pitch_eighth_mm = array!();
            let scale_q12 = array!();
            let mode = match row.next() {
                Some("80") => Mode::Direct,
                Some("12") => Mode::Residual {
                    base_um: read!(),
                    base_g_q16: array!(),
                },
                _ => panic!("missing mode"),
            };
            let q = Query {
                expected_revision,
                p_q8,
                pitch_eighth_mm,
                scale_q12,
                mode,
            };
            // Stage synthetic samples by xyz, independently of the kernel offsets.
            let mut brick = [-128; 32768];
            let [x, y, z] = p_q8.map(|p| usize::from((p / 256).min(30)));
            for k in z..=z + 1 {
                for j in y..=y + 1 {
                    for i in x..=x + 1 {
                        brick[(k * 32 + j) * 32 + i] = read!();
                    }
                }
            }
            match check_field(
                &Layer {
                    revision,
                    lo,
                    hi,
                    bytes: &brick,
                },
                &q,
            ) {
                Err(e) => println!("{e:?}"),
                Ok(hit) => {
                    let [x, y, z] = hit.g_num;
                    let [d, a, b, c] = metric(hit, q);
                    println!(
                        "Use {} {} {x} {y} {z} {} {d:e} {a:e} {b:e} {c:e}",
                        hit.d_um_num, D_DEN, hit.g_den
                    );
                }
            }
        }
        Some("T") => {
            let revisions = array!();
            let tolerance = read!();
            let error = match row.next().unwrap() {
                "-" => None,
                value => Some(value.parse().unwrap()),
            };
            let relative = core::array::from_fn(|_| core::array::from_fn(|_| array!()));
            match support(&Support {
                revisions,
                relative,
                tolerance,
                error,
            }) {
                Ok(()) => println!("Pass"),
                Err(e) => println!("{e:?}"),
            }
        }
        Some("S") => {
            let revision = read!();
            let expected = read!();
            let available = read!();
            let radii = array!();
            let margin = match row.next().unwrap() {
                "-" => None,
                value => Some(value.parse().unwrap()),
            };
            let finger = core::array::from_fn(|_| array!());
            let blocker = core::array::from_fn(|_| array!());
            let s = Sweep {
                revision,
                finger,
                blocker,
                radii,
                margin,
            };
            match check_arc(&s, expected, available) {
                Err(e) => println!("{e:?}"),
                Ok(proof) => println!(
                    "Proof {} {}",
                    proof.through.map(i32::from).unwrap_or(-1),
                    proof.splits
                ),
            }
        }
        _ => panic!("unknown probe"),
    }
    assert!(row.next().is_none());
}

const REPEATS: usize = 256;

fn measure<T>(inputs: &[T], op: impl Fn(&T)) -> u128 {
    let start = Instant::now();
    for _ in 0..REPEATS {
        for row in black_box(inputs) {
            op(row);
        }
    }
    start.elapsed().as_nanos()
}

fn bench_pair<T>(name: &str, inputs: &[T], reference: impl Fn(&T), trial: impl Fn(&T)) {
    for j in 0..=12 {
        let (a, b) = if j % 2 == 0 {
            (measure(inputs, &reference), measure(inputs, &trial))
        } else {
            let b = measure(inputs, &trial);
            (measure(inputs, &reference), b)
        };
        if j > 0 {
            println!("{name} {} {a} {b}", REPEATS * inputs.len());
        }
    }
}

fn corpus(timed: bool) {
    let mut seed = 2701u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let brick = core::array::from_fn(|_| (next() % 41) as i8 - 20);
    let layer = Layer {
        revision: 1,
        bytes: &brick,
        lo: [0; 3],
        hi: [31; 3],
    };
    let mut fields = Vec::new();
    let mut paths = Vec::new();
    let mut root = Vec::new();
    let mut deep = Vec::new();
    let (mut used, mut clear, mut visits) = (0, 0, 0);
    for i in 0..4096 {
        let q = Query {
            expected_revision: 1,
            p_q8: core::array::from_fn(|_| (next() % 7937) as u16),
            pitch_eighth_mm: [88, 96, 104],
            scale_q12: [-4096, 5120, 3072],
            mode: if i % 2 == 0 {
                Mode::Direct
            } else {
                Mode::Residual {
                    base_um: 3800,
                    base_g_q16: [0, 65536, 0],
                }
            },
        };
        used += usize::from(check_field(&layer, &q).is_ok());
        fields.push(q);
        // Synthetic crossing, tangent, disjoint, glancing and starting overlaps.
        let h = (next() % 3000) as i32;
        let y = (next() % 1200) as i32;
        let r = 120 + (next() % 400) as i32;
        let (left, x, right) = match i % 8 {
            0 => (r, r, r),
            1 => (r + 1, r + 1, r + 1),
            2 => (0, 0, 0),
            3 => (y, y, y),
            4 => (r + 800, -h, r + 600),
            _ => (r + h, r + y, r + h),
        };
        let mut finger = [[left, -h, 0], [x, 0, 0], [right, h, 0]];
        let blocker: Arc =
            core::array::from_fn(|_| core::array::from_fn(|_| (next() % 10_000) as i32));
        for j in 0..3 {
            for k in 0..3 {
                finger[j][k] += blocker[j][k];
            }
        }
        let path = Sweep {
            revision: 7,
            finger,
            blocker,
            radii: [80, r as u16 - 90],
            margin: Some(10),
        };
        let proof = check_arc(&path, 7, 8).unwrap();
        clear += usize::from(proof.through == Some(END));
        visits += usize::from(proof.splits);
        match proof.splits {
            0 => root.push(path),
            8 => deep.push(path),
            _ => {}
        }
        paths.push(path);
    }
    println!(
        "cases 4096 used {used} clear {clear} splits {visits} zero {} eight {}",
        root.len(),
        deep.len()
    );
    if timed {
        bench_pair(
            "field",
            &fields,
            |q| {
                let _ = black_box(sample::<true>(&layer, q));
            },
            |q| {
                let _ = black_box(sample::<false>(&layer, q));
            },
        );
        for (name, bank) in [("sweep", &paths), ("zero", &root), ("eight", &deep)] {
            bench_pair(
                name,
                bank,
                |s| {
                    let _ = black_box(sweep::<true>(s, 7, 8));
                },
                |s| {
                    let _ = black_box(sweep::<false>(s, 7, 8));
                },
            );
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args.len(), 2);
    match args[1].as_str() {
        "--bench" => corpus(true),
        "--check" => corpus(false),
        "--probe" => {
            for line in io::stdin().lock().lines() {
                probe(&line.unwrap());
            }
        }
        _ => panic!("use --bench, --check or --probe"),
    }
}
