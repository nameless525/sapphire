// Compare captures in deterministic round order before computing statistics.
use std::{env, fs};

fn number(field: &str) -> u64 {
    let value = field.parse::<u64>().expect("expected an unsigned integer");
    assert_eq!(field, value.to_string(), "noncanonical decimal");
    value
}

// The first ten fields are required to agree across runs. Also check their
// meaning even if the same invalid value appears in both captures.
fn validate(row: &[&str], m: u64, case: &str, pair: usize) -> (u64, u64, u64) {
    let cap = if m == 30208 { 25000 } else { 100000 };
    let seed = 0x1234_5678 ^ ((pair + 6) as u32).wrapping_mul(0x7f4a7c15);
    let n = match case {
        "dense" => 19 * cap / 20,
        "half" => cap / 2,
        "sparse" => cap / 16,
        _ => cap,
    };
    assert_eq!(number(row[0]), m);
    assert_eq!(row[1], case);
    assert_eq!(number(row[2]), pair as u64);
    assert_eq!(number(row[3]), seed as u64);
    assert_eq!(number(row[4]), n);
    let cursor = row[5] == "cursor";
    assert!(cursor || row[5] == "direct", "invalid route");
    // Below 30% load the selector reads 256 homes and allows 64 repeats, else C/32 and none.
    let (fewest, limit) = if 10 * n < 3 * cap { (66, 256) } else { (2, cap / 32) };
    let (probes, wrap, moves, prefix) = (
        number(row[6]),
        number(row[7]),
        number(row[8]),
        number(row[9]),
    );
    assert!((n..=16 * n).contains(&probes));
    // Distinct wrapped destinations need at least 1 + ... + wrap steps.
    assert!(wrap <= n && wrap * (wrap + 1) / 2 <= probes - n);
    assert!(moves <= probes - n);
    if cursor {
        assert!((fewest..=limit).contains(&prefix));
        assert!(probes > n && wrap <= 4095 && moves <= 15 * n / 2);
    } else {
        assert!(prefix == 0 || prefix == limit);
    }
    match case {
        "ascending" => assert_eq!(moves, 0),
        "wrapped" => assert!(probes == 11 * n && wrap == 20 && moves <= n / 2),
        "injective" => assert_eq!(probes, n),
        _ => {}
    }
    (probes, wrap, moves)
}

// Timing fields are u64 on disk. Widen before adding or multiplying.
type Times = [[u128; 36]; 3];

fn median_us(sorted: &[u128]) -> f64 {
    let len = sorted.len();
    (sorted[(len - 1) / 2] + sorted[len / 2]) as f64 / 2000.
}

fn hits(t: &Times, i: usize) -> bool {
    10 * t[1][i] <= 3 * t[2][i]
}

fn main() {
    let mut paths = env::args().skip(1);
    let left = fs::read_to_string(paths.next().unwrap()).unwrap();
    let right = fs::read_to_string(paths.next().unwrap()).unwrap();
    assert!(paths.next().is_none());
    assert!(left.ends_with('\n') && right.ends_with('\n'));
    let mut a = left.lines();
    let mut b = right.lines();
    for lines in [&mut a, &mut b] {
        assert_eq!(
            lines.next(),
            Some("m,case,pair,seed,n,route,probes,wrap,moves,prefix,original_ns,split_ns,radix_ns")
        );
    }
    let mut captures = Vec::new();
    for m in [30208, 120832] {
        let mut random = [(0, 0); 36];
        for case in [
            "random",
            "ascending",
            "dense",
            "wrapped",
            "sequential",
            "injective",
            "half",
            "sparse",
        ] {
            let mut times = [[[0u128; 36]; 3]; 2];
            let mut sequential = None;
            for pair in 0..36 {
                let x = a.next().unwrap().split(',').collect::<Vec<_>>();
                let y = b.next().unwrap().split(',').collect::<Vec<_>>();
                assert_eq!(x.len(), 13);
                assert_eq!(y.len(), 13);
                assert_eq!(&x[..10], &y[..10]);
                let counters = validate(&x, m, case, pair);
                let (probes, wrap, _) = counters;
                match case {
                    "random" => random[pair] = (probes, wrap),
                    "ascending" => assert_eq!(random[pair], (probes, wrap)),
                    "sequential" => assert_eq!(*sequential.get_or_insert(counters), counters),
                    _ => {}
                }
                for (t, row) in times.iter_mut().zip([x, y]) {
                    for i in 0..3 {
                        t[i][pair] = number(row[10 + i]) as u128;
                        assert!(t[i][pair] > 0);
                    }
                }
            }
            captures.push((m, case, times, random));
        }
    }
    assert_eq!((a.next(), b.next()), (None, None));
    println!(
        "m case run  original_us split_us radix_us  saved_vs_original_% saved_vs_radix_%  pairs>=70_vs_radix  slower_than_original  slower_than_radix"
    );
    for &(m, case, times, _) in &captures {
        for (run, mut t) in times.into_iter().enumerate() {
            let target = (0..36).filter(|&i| hits(&t, i)).count();
            let regress = (0..36).filter(|&i| t[1][i] > t[0][i]).count();
            let loses = (0..36).filter(|&i| t[1][i] > t[2][i]).count();
            print!("{m} {case} {}", run + 1);
            let stats = t.each_mut().map(|x| {
                x.sort_unstable();
                let median = median_us(x);
                let tail = x[34] as f64 / 1000.;
                print!(" {median:.1}/{tail:.1}");
                (median, tail)
            });
            for (med, tail) in [stats[0], stats[2]] {
                print!(
                    " {:.2}/{:.2}",
                    100. * (1. - stats[1].0 / med),
                    100. * (1. - stats[1].1 / tail)
                );
            }
            println!(" {target} {regress} {loses}");
        }
    }
    println!(
        "m random_run wrap split_median_us radix_median_us saved_vs_radix_% pairs>=70_vs_radix"
    );
    for (m, case, times, random) in captures {
        if case != "random" {
            continue;
        }
        for (run, t) in times.iter().enumerate() {
            for wrapped in [false, true] {
                let indices: Vec<_> = (0..36).filter(|&i| (random[i].1 != 0) == wrapped).collect();
                if indices.is_empty() {
                    continue;
                }
                let group_median = |channel: usize| {
                    let mut values: Vec<_> = indices.iter().map(|&i| t[channel][i]).collect();
                    values.sort_unstable();
                    median_us(&values)
                };
                let split = group_median(1);
                let radix = group_median(2);
                let target = indices.iter().filter(|&&i| hits(t, i)).count();
                let label = if wrapped { "nonzero" } else { "zero" };
                println!(
                    "{m} {} {label} {split:.1} {radix:.1} {:.2} {target}/{}",
                    run + 1,
                    100. * (1. - split / radix),
                    indices.len()
                );
            }
        }
    }
}
