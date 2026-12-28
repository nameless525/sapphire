//! Optional direct readback through the actual W15 and W9 implementations.
#![forbid(unsafe_code)]
#[allow(dead_code)]
#[path = "../world_sim_core_v2.rs"]
mod world;
use polities_society_camp::{Lc5Cohort44, Lc5Cut};
use std::io::{self, Read, Write};
pub use world::*;

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    match std::env::args().nth(1).as_deref() {
        Some("--growth") => {
            for x in 0..=8 * 65536 {
                for r in [-65536, 0, 65536] {
                    let y = worldscale_fields_econ::orchard_bloom_v1(x, 8 * 65536, r).unwrap();
                    out.write_all(&y.to_le_bytes())?;
                }
            }
        }
        Some("--rows") => {
            let mut input = io::stdin().lock();
            let mut header = [0u8; 4];
            input.read_exact(&mut header)?;
            for _ in 0..u32::from_le_bytes(header) {
                // count, slot, ordinal, due, 10 names, 10 live wheel seconds, BS1, LC5.
                let mut bytes = [0u8; 182];
                input.read_exact(&mut bytes)?;
                let word = |i| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
                let wide = |i| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
                let roster: [(u16, u8); 10] =
                    std::array::from_fn(|i| (word(12 + i * 3), bytes[14 + i * 3]));
                let cut = Lc5Cut {
                    roster: &roster[..usize::from(bytes[0])],
                    slot: usize::from(bytes[1]),
                    season: word(2),
                    due_sec: &std::array::from_fn(|i| wide(42 + i * 8)),
                    expected_due_sec: wide(4),
                    totals: std::array::from_fn(|i| {
                        u32::from_le_bytes(bytes[122 + i * 4..126 + i * 4].try_into().unwrap())
                    }),
                    capacities: [8 * 65536; 4],
                };
                let row = Lc5Cohort44::decode(&bytes[138..], &cut).unwrap();
                out.write_all(&row.encode(&cut).unwrap())?;
                for x in row.lanes(&cut).unwrap().into_iter().flatten() {
                    out.write_all(&x.to_le_bytes())?;
                }
            }
            assert_eq!(input.read(&mut header)?, 0);
        }
        _ => panic!("expected --growth or --rows"),
    }
    out.flush()
}
