//! Opt-in paired measurements. All three paths pay for bucketing and
//! certificate recovery. The selected path also pays for the decision.
use super::*;
use solver::{analyze_with, Deadlines, Method};
use std::hint::black_box;
use std::time::Instant;

fn sample(
    name: &str,
    bells: u32,
    residents: u32,
    span: u32,
    copies: usize,
    repeats: u128,
) -> Result<()> {
    let mut x = 0x1bca_f54a_0dbb_c201_u64;
    let mut draw = |bound: u32| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 32) as u32 % bound
    };
    let mut choices = buffer(8 * copies * residents as usize)?;
    for resident in 0..residents {
        for _ in 0..8 {
            let first = draw(bells);
            let last = first + draw(span.min(bells - first));
            for _ in 0..copies {
                choices.push(Choice {
                    resident,
                    first,
                    last,
                });
            }
        }
    }
    let cap = (0..bells)
        .map(|_| draw(4 * residents / bells + 1))
        .collect::<Vec<_>>();
    let expected = analyze_with(&cap, residents, &choices, Some(Method::Histogram))?;
    let due = Deadlines::new::<false>(bells as usize, residents, &choices)?;
    let (selected, mut latest) = due.select(None)?;
    let mut updates = 0_u64;
    for events in due.by_deadline() {
        for e in events {
            let after = &mut latest[e.resident as usize];
            if *after <= e.first {
                *after = e.first + 1;
                updates += 1;
            }
        }
    }
    drop(due);
    drop(latest);
    let cells = u64::from(bells) * u64::from(bells + 1) / 2;
    println!("{name} bells={bells} residents={residents} options={} span={span} copies={copies} selected={selected:?} cells={cells} updates={updates} minimum={} repeats={repeats}", choices.len(), expected.minimum);

    let methods = [
        ("histogram", Some(Method::Histogram)),
        ("tree", Some(Method::Tree)),
        ("selected", None),
    ];
    let mut times = [[0; 9]; 3];
    for pass in 0..=9 {
        for shift in 0..methods.len() {
            let lane = (pass + shift) % methods.len();
            let method = methods[lane].1;
            let mut elapsed = 0;
            for _ in 0..repeats {
                let start = Instant::now();
                let result = black_box(analyze_with(
                    black_box(&cap),
                    residents,
                    black_box(&choices),
                    method,
                )?);
                elapsed += start.elapsed().as_nanos();
                assert_eq!(result, expected);
            }
            if pass != 0 {
                times[lane][pass - 1] = elapsed / repeats;
            }
        }
    }
    for (lane, (label, _)) in methods.iter().enumerate() {
        let samples = &mut times[lane];
        samples.sort_unstable();
        println!(
            "  {label} min/median/max ns {}/{}/{}",
            samples[0], samples[4], samples[8]
        );
    }
    Ok(())
}

pub(super) fn run() -> Result<()> {
    sample("busy", 64, 8192, 8, 1, 4)?;
    sample("local", 512, 4096, 8, 1, 4)?;
    sample("district", 2048, 4096, 8, 1, 2)?;
    sample("sparse", 8192, 4096, 8, 1, 1)?;
    sample("wide", 8192, 4096, 8192, 1, 1)?;
    sample("repeated", 1024, 256, 8, 32, 4)?;
    sample("uneven", 3073, 4096, 20, 1, 2)
}
