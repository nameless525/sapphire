#![forbid(unsafe_code)]
// M7 fixture consumer. The input comes from the trusted Python bake in this
// process pipeline. The dense expansion exists only as a benchmark control.
use std::hint::black_box;
use std::io::{self, Read, Write};
use std::mem::size_of;
use std::time::Instant;

type Pair = [f32; 6];
type Dense = [[[Pair; 4]; 4]; 8];

#[repr(C, align(16))]
struct Table {
    keys: [u32; 8],
    spans: [[[u8; 2]; 4]; 8],
    values: [Pair; 50],
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Input {
    doors: u8,
    lamp: bool,
    ambient: [[u16; 3]; 3],
}

#[repr(C, align(16))]
#[derive(Debug, PartialEq)]
struct Tail([[u32; 4]; 9]);

const _: () = {
    assert!(size_of::<Table>() == 1296);
    assert!(size_of::<Input>() == 20);
    assert!(size_of::<Tail>() == 144);
    assert!(size_of::<Dense>() == 3072);
};

impl Table {
    fn read() -> Self {
        let mut input = io::stdin().lock();
        let mut buf = [0u8; 1296];
        input.read_exact(&mut buf).unwrap();
        assert_eq!(input.read(&mut [0]).unwrap(), 0);
        let word = |p: usize| u32::from_le_bytes(buf[p..p + 4].try_into().unwrap());
        let result = Self {
            keys: std::array::from_fn(|i| word(4 * i)),
            spans: std::array::from_fn(|m| {
                std::array::from_fn(|pair| {
                    let p = 32 + 8 * m + 2 * pair;
                    [buf[p], buf[p + 1]]
                })
            }),
            values: std::array::from_fn(|i| {
                std::array::from_fn(|c| f32::from_bits(word(96 + i * 24 + c * 4)))
            }),
        };
        let mut seen = 0u8;
        for key in result.keys {
            seen |= 1 << (key & 7);
        }
        assert_eq!(seen, 255);
        for &v in result.values.iter().flatten() {
            assert!((4096.0 * f32::MIN_POSITIVE..=8192.0 / 4.0).contains(&v));
        }
        result
    }

    fn expand(&self) -> Dense {
        std::array::from_fn(|m| {
            std::array::from_fn(|p| {
                let [offset, code] = self.spans[m][p].map(usize::from);
                let first = code & 3;
                let count = 1 + (code >> 2);
                let mut row = [[0.0; 6]; 4];
                row[first..first + count].copy_from_slice(&self.values[offset..offset + count]);
                row
            })
        })
    }
}

#[inline(always)]
fn term(values: Pair, rgb: [f32; 3]) -> Pair {
    std::array::from_fn(|i| values[i] * rgb[i % 3])
}

#[inline(always)]
fn plus(a: Pair, b: Pair) -> Pair {
    std::array::from_fn(|i| a[i] + b[i])
}

const DENSE: u8 = 0;
const SPANS: u8 = 1;
const OPEN: u8 = 2;

#[inline(never)]
fn apply<const MODE: u8>(keys: &[u32; 8], table: &Table, dense: &Dense, input: Input) -> Tail {
    let m = usize::from(input.doors);
    assert!(m < 8);
    let [sky, tea, dusk] = input.ambient.map(|row| {
        row.map(|v| {
            assert!(v <= 4096);
            f32::from(v) * (1.0 / 4096.0)
        })
    });
    let s = [[f32::from(u8::from(input.lamp)); 3], sky, tea, dusk];
    let mut out = Tail([[0; 4]; 9]);
    out.0[0] = [0x31594151, 255, 0, 0];
    for p in 0..4 {
        let both = if MODE == DENSE || (MODE == OPEN && m == 7) {
            // The all-open block begins after 1² + 2² + 3² pairs.
            let w = if MODE == DENSE {
                &dense[m][p][..]
            } else {
                &table.values[14 + 4 * p..18 + 4 * p]
            };
            let a = plus(term(w[0], s[0]), term(w[1], s[1]));
            let b = plus(a, term(w[2], s[2]));
            plus(b, term(w[3], s[3]))
        } else {
            let [offset, code] = table.spans[m][p].map(usize::from);
            let first = code & 3;
            let count = 1 + (code >> 2);
            let w = &table.values[offset..offset + count];
            let active = &s[first..first + count];
            let mut pair = term(w[0], active[0]);
            for j in 1..count {
                pair = plus(pair, term(w[j], active[j]));
            }
            pair
        };
        for side in 0..2 {
            let key = keys[2 * p + side];
            let [r, g, b] = std::array::from_fn(|i| both[side * 3 + i].to_bits());
            out.0[1 + (key & 7) as usize] = [key, r, g, b];
        }
    }
    out
}

// All eight masks, both lamp states, dark, bright, minimum positive and mixed Q12.
fn sample(i: usize) -> Input {
    Input {
        doors: (i & 7) as u8,
        lamp: (i & 8) != 0,
        ambient: match i / 16 {
            0 => [[0; 3]; 3],
            1 => [[4096; 3]; 3],
            2 => [[1; 3]; 3],
            _ => std::array::from_fn(|k| {
                std::array::from_fn(|c| ((i * 2801 + k * 487 + c * 697) % 4097) as u16)
            }),
        },
    }
}

fn timed<const MODE: u8>(table: &Table, dense: &Dense, batch: &[Input; 256]) -> f64 {
    const N: usize = 1 << 17;
    let start = Instant::now();
    for i in 0..N {
        let v = black_box(batch[i & 255]);
        black_box(apply::<MODE>(&table.keys, table, dense, v));
    }
    start.elapsed().as_secs_f64() * (1e9 / N as f64)
}

fn main() {
    let table = Table::read();
    let dense = table.expand();
    let bench = std::env::args().nth(1).as_deref() == Some("--bench");
    let mut out = io::BufWriter::new(io::stdout().lock());
    for i in 0..256 {
        let s = sample(i);
        let tail = apply::<SPANS>(&table.keys, &table, &dense, s);
        assert_eq!(tail, apply::<DENSE>(&table.keys, &table, &dense, s));
        assert_eq!(tail, apply::<OPEN>(&table.keys, &table, &dense, s));
        if !bench {
            for word in tail.0.iter().flatten() {
                out.write_all(&word.to_le_bytes()).unwrap();
            }
        }
    }
    if bench {
        for mode in ["closed", "balanced", "open"] {
            let batch = std::array::from_fn(|i| {
                let mut s = sample(i);
                if mode != "balanced" {
                    s.doors = if mode == "open" { 7 } else { 0 };
                }
                s
            });
            for trial in 0..10 {
                let mut ns = [0.0; 3];
                for j in 0..3 {
                    let slot = (trial + j) % 3;
                    ns[slot] = match slot {
                        0 => timed::<DENSE>(&table, &dense, &batch),
                        1 => timed::<SPANS>(&table, &dense, &batch),
                        _ => timed::<OPEN>(&table, &dense, &batch),
                    };
                }
                if trial > 0 {
                    let [a, b, c] = ns;
                    writeln!(out, "{mode} {trial} {a:.3} {b:.3} {c:.3}").unwrap();
                }
            }
        }
    }
}
