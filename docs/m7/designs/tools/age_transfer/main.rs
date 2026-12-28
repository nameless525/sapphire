//! M7 offline MobileHigh100k trial. Preserve the same scheduled identities
//! through paired residency swaps and reverse under a single writer fence.
//! No transaction in this executable admits service, a save or an age decision.
#![forbid(unsafe_code)]

const K: usize = 10; // MobileHigh100k S0 install cap
const BASE: usize = 25_600;
const MICRO: usize = 25_000;
const EXT: usize = 76_800;
const MAX: usize = 75_000;
const COHORT: u32 = 1 << 15;
const MESO: u32 = 1 << 31;
const LOG: usize = 8 + 12 * K;
const STRIPE: usize = 512;
const STRIPES: usize = (BASE + EXT) / STRIPE;
const EDGES: usize = 8;
const WIDE: usize = 128;

type Check<T> = Result<T, &'static str>;
macro_rules! demand {
    ($condition:expr, $why:literal) => {
        if !$condition {
            return Err($why);
        }
    };
}

mod age;
mod career;
mod reservation;
mod resident;
pub use career::{career, Exchange};
#[cfg(not(test))]
mod bench;
mod fixture;
mod masked;
mod roster;
mod snapshot;
#[cfg(test)]
mod tests;

#[cfg(not(test))]
#[doc(hidden)]
pub fn main() {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, None) => {
            fixture::replay();
            println!("PASS M7 age transfer 100000 scheduled, 8 reversible edges, 200 stripes");
        }
        (Some(arg), None) if arg == "--bench" => bench::run(),
        (Some(arg), None) if arg == "--valley" || arg == "--career" => {
            use std::io::Write;
            let output = if arg == "--valley" {
                fixture::replay()
            } else {
                career::observation()
            };
            std::io::stdout()
                .lock()
                .write_all(&output)
                .expect("fixture output");
        }
        _ => {
            eprintln!("usage: age-transfer [--bench | --valley | --career]");
            std::process::exit(2)
        }
    }
}
