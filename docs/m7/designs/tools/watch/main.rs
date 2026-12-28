//! Untimed M7 differential. No game data, clock, files, or network.
#![forbid(unsafe_code)]
mod controls;
mod motif;

use controls::{linear, partition, physical, recursive, runs};
use motif::{first, Orbit, Rule, Stop};

fn tail(mut seed: u32) -> u16 {
    let mut history = 0;
    for _ in 0..6 {
        history = 4 * history + (seed % 3) as u16;
        seed /= 3;
    }
    history
}

fn all_small_rotations() -> u32 {
    let mut count = 0;
    for m in 1..=80 {
        for x in 0..m {
            for d in 0..m {
                for width in 1..=m {
                    let expected = (0..m).find(|&i| (x + i * d) % m < width);
                    assert_eq!(first(x, d, m, width), expected.map(|i| i as u64));
                    // Does the *current* word qualify? This covers every
                    // phase, including empty targets, mirrors and boundary ties.
                    let o = Orbit {
                        x: x as u64,
                        d: d as u64,
                        m: m as u64,
                        len: width as u64,
                    };
                    assert_eq!(o.skip(0, 6), linear(o, 0, 6), "{o:?}");
                    count += 1;
                }
            }
        }
    }
    count
}

fn small_watches() -> u32 {
    let mut count = 0;
    let start = (1 << 32) - 6;
    for q in 2..=14 {
        for b in 0..q {
            for p in 1..=13 {
                for h in 1..q {
                    for w in 1..=p {
                        for r in 1..=h.min(w) {
                            let rule = Rule { p, w, q, h, b, r };
                            let history = tail(count);
                            for n in [0, 5, 6, 17, 39] {
                                let o = rule.span(start, history, n).unwrap();
                                let result = physical(rule, start, history, n);
                                assert_eq!(o.skip(history, n), result, "{rule:?} {history} {n}");
                                assert_eq!(partition(o, history, n), result);
                                assert_eq!(runs(o, history, n), result);
                                let cut = n / 2;
                                let mut split = o.skip(history, cut);
                                if !split.wake {
                                    let at = start + cut * u64::from(p);
                                    let rest = rule.span(at, split.history, n - cut).unwrap();
                                    split = rest.skip(split.history, n - cut);
                                    split.used += cut;
                                }
                                assert_eq!(split, result);
                                count += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    count
}

fn wide(physical_count: u32, horizons: u32) {
    let mut state = 0x5abe_ffca_1234_5678_u64;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..physical_count {
        let q = u32::MAX - (random() >> 40) as u32;
        let b = (random() % q as u64) as u32;
        let p = 1 + (random() % u32::MAX as u64) as u32;
        let h = 1 + (random() % (q - 1) as u64) as u32;
        let w = 1 + (random() % p as u64) as u32;
        let r = 1 + (random() % h.min(w) as u64) as u32;
        let rule = Rule { p, w, q, h, b, r };
        let n = 1 + random() % 4096;
        let start = random() >> 2;
        let history = tail(random() as u32);
        let o = rule.span(start, history, n).unwrap();
        let result = physical(rule, start, history, n);
        assert_eq!(o.skip(history, n), result, "{rule:?}");
        assert_eq!(runs(o, history, n), result);
    }
    for _ in 0..horizons {
        let m = 1 + random() % u32::MAX as u64;
        let x = random() % m;
        let d = random() % m;
        let len = 1 + random() % m;
        let o = Orbit { x, d, m, len };
        let n = random();
        // Abstract horizons. No claim that these world dates fit a u64.
        assert_eq!(o.skip(0, n), partition(o, 0, n), "{o:?} {n}");
        for width in [1, len] {
            assert_eq!(
                first(x as i64, d as i64, m as i64, width as i64),
                recursive(x, d, m, width)
            );
        }
    }
}

fn edges() {
    let tide = Rule {
        p: 86_400,
        w: 2_400,
        q: 89_401,
        h: 3_842,
        b: 13_200,
        r: 120,
    };
    let n = 14_600;
    let stop = tide.span(0, 0, n).unwrap().skip(0, n);
    assert_eq!(
        stop,
        Stop {
            used: 3604,
            history: 0b01_10_10_10_01_01,
            wake: true
        }
    );
    let short = Rule { h: 3841, ..tide };
    assert!(!short.span(0, 0, n).unwrap().skip(0, n).wake);
    assert_eq!(
        physical(short, 0, 0, n),
        short.span(0, 0, n).unwrap().skip(0, n)
    );
    let edge = u64::MAX - u64::from(tide.w);
    assert!(tide.span(edge, 0, 1).is_some());
    assert!(tide.span(edge + 1, 0, 1).is_none());
    assert!(tide.span(0, 0, u64::MAX).is_none());
    assert!(tide.span(0, 0x003, 1).is_none());
    assert!(tide.span(0, 0x1000, 1).is_none());
    assert!((Rule { r: 0, ..tide }).span(0, 0, 1).is_none());
    assert!((Rule { b: tide.q, ..tide }).span(0, 0, 1).is_none());
    assert!((Rule { h: tide.q, ..tide }).span(0, 0, 1).is_none());
    let m = u32::MAX as i64;
    for d in [1, 2, m / 2, m / 2 + 1, m - 2, m - 1] {
        for x in [1, m / 2, m - 1] {
            assert_eq!(
                first(x, d, m, 1),
                recursive(x as u64, d as u64, m as u64, 1)
            );
        }
    }
}

fn main() {
    edges();
    let first = all_small_rotations();
    let physical = small_watches();
    let (count, horizons) = (30_000, 1_000_000);
    wide(count, horizons);
    println!("watch ok first={first} physical={physical} wide={count} horizons={horizons}");
}
