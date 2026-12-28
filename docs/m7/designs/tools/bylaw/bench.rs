//! Optional standalone timing of compilation on authorized rows.
//! Compare against a direct neighborhood table with a subset zeta transform.
#![forbid(unsafe_code)]

mod hall;

use std::hint::black_box;
use std::time::Instant;

type Row = (u32, u8, u8);
type Answer = Option<(u64, u64)>;
type Kernel = fn(&[Row], &[u8]) -> Answer;
const PACKETS: usize = 128;
const REPEATS: usize = 128;
const ROUNDS: usize = 11;

const DOWN: [u64; 64] = {
    let mut words = [0; 64];
    let mut h = 0;
    while h < 64 {
        let mut x = 0;
        while x < 64 {
            if x & h == x {
                words[h] |= 1u64 << x;
            }
            x += 1;
        }
        h += 1;
    }
    words
};

// One 16-bit witness set per frontage, three per profile. Distinct IDs
// receive one bit each in order of appearance. Equal tuples are allowed.
fn zeta(rows: &[Row], harms: &[u8]) -> Answer {
    if rows.len() > 12 || harms.len() > 12 - rows.len() {
        return None;
    }
    let mut barred = 0;
    for &h in harms {
        barred |= *DOWN.get(usize::from(h))?;
    }
    if barred == u64::MAX || rows.len() < 3 {
        let mut prev = (0, 0, 0);
        for &row @ (w, g, p) in rows {
            if w == 0 || g > 2 || p > 63 || row < prev {
                return None;
            }
            prev = row;
        }
        return Some((0, 0));
    }
    let mut table = [0u64; 64];
    let mut bit = 0u64;
    let mut prev = (0, 0, 0);
    let mut seen = 0u8;
    let common = rows[0].2;
    let mut shared = true;
    for &row @ (w, g, p) in rows {
        if w == 0 || g > 2 || p > 63 || row < prev {
            return None;
        }
        if w != prev.0 {
            bit = if bit == 0 { 1 } else { bit << 1 };
        }
        seen |= 1u8 << g;
        shared &= p == common;
        table[usize::from(p)] |= bit << (16 * g);
        prev = row;
    }
    if seen != 7 || bit < 4 {
        return Some((0, 0));
    }
    if shared {
        let (seasonal, standing) = thresholds(table[usize::from(common)]);
        let up = DOWN[usize::from(63 - common)].reverse_bits() & !barred;
        return Some((if seasonal { up } else { 0 }, if standing { up } else { 0 }));
    }
    // Every applicable trial at its exact profile contributes to all supersets.
    macro_rules! propagate {
        ($step:expr) => {
            for block in table.chunks_exact_mut(2 * $step) {
                let (low, high) = block.split_at_mut($step);
                for (dst, src) in high.iter_mut().zip(low) {
                    *dst |= *src;
                }
            }
        };
    }
    propagate!(1);
    propagate!(2);
    propagate!(4);
    propagate!(8);
    propagate!(16);
    propagate!(32);
    let mut seasonal = 0u64;
    let mut standing = 0u64;
    for (x, word) in table.into_iter().enumerate() {
        let (s, t) = thresholds(word);
        seasonal |= u64::from(s) << x;
        standing |= u64::from(t) << x;
    }
    Some((seasonal & !barred, standing & !barred))
}

#[inline(always)]
fn thresholds(word: u64) -> (bool, bool) {
    let a = word as u16;
    let b = (word >> 16) as u16;
    let c = (word >> 32) as u16;
    let singles = a.count_ones().min(b.count_ones()).min(c.count_ones());
    let pairs = (a | b)
        .count_ones()
        .min((a | c).count_ones())
        .min((b | c).count_ones());
    let total = (a | b | c).count_ones();
    (
        singles >= 1 && pairs >= 2 && total >= 3,
        singles >= 2 && pairs >= 3 && total >= 4,
    )
}

#[derive(Default)]
struct Packet {
    rows: Vec<Row>,
    harms: Vec<u8>,
}

fn packets(shape: &str) -> Vec<Packet> {
    let mut state = 712_953u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state >> 8
    };
    (0..PACKETS)
        .map(|_| {
            let mut packet = Packet::default();
            let p = (next() % 64) as u8;
            let mask = (next() % 64) as u8;
            let tight = [(1, 0), (1, 1), (2, 0), (2, 1), (3, 2), (4, 2)];
            let surplus = [(1, 0), (1, 2), (2, 0), (2, 1), (3, 1), (4, 2)];
            match shape {
                "empty" => (),
                "two" => packet.rows.extend([(1, 1, p), (2, 2, mask)]),
                "shared" => {
                    let graph = if next() % 2 == 0 { tight } else { surplus };
                    packet.rows.extend(graph.map(|(w, g)| (w, g, p)));
                }
                "varied" => {
                    for (w, g) in surplus {
                        packet.rows.push((w, g, (next() % 64) as u8 & mask));
                    }
                }
                "absent" => {
                    for i in 0..12 {
                        packet
                            .rows
                            .push((i + 1, (i % 2) as u8, (next() % 64) as u8));
                    }
                }
                "distinct" => {
                    for i in 0..12 {
                        packet
                            .rows
                            .push((i + 1, (i % 3) as u8, (next() & next() & 63) as u8));
                    }
                }
                "barred" | "mixed" => {
                    for (w, g) in surplus.into_iter().chain(tight).take(10) {
                        packet.rows.push((w, g, (next() & next() & 63) as u8));
                    }
                    packet
                        .harms
                        .extend([p, if shape == "barred" { 63 } else { mask }]);
                }
                _ => unreachable!(),
            }
            packet.rows.sort_unstable();
            packet
        })
        .collect()
}

#[inline(never)]
fn batch(kernel: Kernel, cases: &[Packet], out: &mut [Answer]) -> u128 {
    let start = Instant::now();
    for group in out.chunks_exact_mut(cases.len()) {
        for (dst, case) in group.iter_mut().zip(cases) {
            *dst = kernel(black_box(&case.rows), black_box(&case.harms));
        }
    }
    start.elapsed().as_nanos()
}

fn main() {
    let count = PACKETS * REPEATS;
    println!(
        "{} packets x {} passes x {} alternating pairs, target {}",
        PACKETS,
        REPEATS,
        ROUNDS,
        std::env::consts::ARCH
    );
    println!("ns per complete docket, p25 / median / p75. Last column is paired wins.");
    for shape in [
        "empty", "two", "shared", "varied", "absent", "distinct", "mixed", "barred",
    ] {
        let cases = packets(shape);
        let mut a = vec![None; count];
        let mut b = vec![None; count];
        let mut z = [0u128; ROUNDS];
        let mut t = [0u128; ROUNDS];
        let mut wins = 0;
        batch(zeta, &cases, &mut a);
        batch(hall::compile, &cases, &mut b);
        assert_eq!(a, b);
        assert!(a.iter().all(Option::is_some));
        for i in 0..ROUNDS {
            if i % 2 == 0 {
                z[i] = batch(zeta, &cases, &mut a);
                t[i] = batch(hall::compile, &cases, &mut b);
            } else {
                t[i] = batch(hall::compile, &cases, &mut b);
                z[i] = batch(zeta, &cases, &mut a);
            }
            assert_eq!(a, b);
            wins += u32::from(t[i] < z[i]);
        }
        z.sort_unstable();
        t.sort_unstable();
        let ns = |v: u128| v as f64 / count as f64;
        println!("{shape:8} zeta {:6.2} / {:6.2} / {:6.2} threshold {:6.2} / {:6.2} / {:6.2}  {wins:2}/{ROUNDS}",
                 ns(z[2]),ns(z[5]),ns(z[8]),ns(t[2]),ns(t[5]),ns(t[8]));
    }
}
