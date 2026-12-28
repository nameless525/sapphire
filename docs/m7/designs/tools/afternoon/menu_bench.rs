//! Exact controls for the differential. Timings require an explicit flag.

use super::*;
use std::hint::black_box;
use std::time::Instant;

fn record(report: &mut Report, start: usize, adaptive: i32) -> Result<()> {
    let span = Span {
        start: start as u32,
        len: (report.masks.len() - start) as u32,
    };
    report.push(
        Row {
            span,
            free: 0,
            adaptive,
        },
        LIMITS.output,
    )
}

fn width(report: &Report, ids: &[u32], op: Join) -> i32 {
    ids.iter()
        .map(|&id| report.rows[id as usize].adaptive)
        .reduce(|a, b| op.width(a, b))
        .unwrap()
}

// Process high numbers first. No later candidate can cover a kept one.
// A uniform rank needs deduplication alone.
fn prune(values: &mut Vec<u32>, work: &mut Metrics) -> Result<()> {
    values.sort_unstable();
    values.dedup();
    let n = values.len();
    if n < 2
        || values
            .iter()
            .all(|v| v.count_ones() == values[0].count_ones())
    {
        return Ok(());
    }
    let mut kept = n;
    for i in (0..n).rev() {
        let x = values[i];
        let cover = values[kept..].iter().position(|&y| x & !y == 0);
        work.hits += cover.map_or(n - kept, |i| i + 1);
        if work.hits > 1 << 27 {
            return Err("dominance limit");
        }
        if cover.is_none() {
            kept -= 1;
            values[kept] = x;
        }
    }
    values.copy_within(kept.., 0);
    values.truncate(n - kept);
    Ok(())
}

fn candidates(buf: &mut Vec<u32>, n: usize, work: &mut Metrics) -> Result<()> {
    reserve(buf, n, LIMITS.output, "candidate limit")?;
    work.calls += n;
    if work.calls > 1 << 25 {
        return Err("candidate work limit");
    }
    Ok(())
}

pub(super) fn explicit(dag: &Dag) -> Result<(Report, Metrics)> {
    let mut work = Metrics::default();
    let mut report = Report::new(dag.gates.len())?;
    let mut front = Vec::new();
    let mut temp = Vec::new();
    for gate in &dag.gates {
        front.clear();
        let adaptive = match *gate {
            Gate::Closed => -1,
            Gate::Exit(mask) => {
                front.push(mask);
                mask.count_ones() as i32
            }
            Gate::Fork(op, ref range) => {
                let ids = &dag.arcs[range.clone()];
                if op == Join::Pick {
                    for &id in ids {
                        let rows = report.rows[id as usize].span.indices();
                        candidates(&mut front, rows.len(), &mut work)?;
                        front.extend_from_slice(&report.masks[rows]);
                    }
                    prune(&mut front, &mut work)?;
                } else {
                    let rows = &report.masks[report.rows[ids[0] as usize].span.indices()];
                    candidates(&mut front, rows.len(), &mut work)?;
                    front.extend_from_slice(rows);
                    for &id in &ids[1..] {
                        let rows = &report.masks[report.rows[id as usize].span.indices()];
                        temp.clear();
                        let n = front
                            .len()
                            .checked_mul(rows.len())
                            .ok_or("candidate limit")?;
                        candidates(&mut temp, n, &mut work)?;
                        for &x in &front {
                            temp.extend(rows.iter().map(|y| x & y));
                        }
                        prune(&mut temp, &mut work)?;
                        std::mem::swap(&mut front, &mut temp);
                    }
                }
                width(&report, ids, op)
            }
        };
        let start = report.masks.len();
        reserve(
            &mut report.masks,
            front.len(),
            LIMITS.output,
            "output limit",
        )?;
        report.masks.extend_from_slice(&front);
        record(&mut report, start, adaptive)?;
    }
    work.bytes = report.bytes() + bytes(&front) + bytes(&temp);
    Ok((report, work))
}

// Dense downsets, blocked into u64 words. Remove both the within-word
// immediate shadows and those from every adjacent higher block.
pub(super) fn dense(dag: &Dag) -> Result<(Report, Metrics)> {
    let words = 1usize << dag.bits.saturating_sub(6);
    let n = words.checked_mul(dag.gates.len()).ok_or("bitmap limit")?;
    if n > 1 << 23 || dag.arcs.len() > (1 << 27) / words {
        return Err("bitmap limit");
    }
    let mut work = Metrics {
        cells: n,
        ..Metrics::default()
    };
    let mut data = buffer(n)?;
    data.resize(n, 0_u64);
    let mut report = Report::new(dag.gates.len())?;
    for (i, gate) in dag.gates.iter().enumerate() {
        let (before, after) = data.split_at_mut(i * words);
        let block = &mut after[..words];
        let start = report.masks.len();
        let adaptive = match *gate {
            Gate::Closed => -1,
            Gate::Exit(mask) => {
                let high = mask as usize >> 6;
                let mut sub = high;
                loop {
                    block[sub] = DOWN[mask as usize & 63];
                    if sub == 0 {
                        break;
                    }
                    sub = (sub - 1) & high;
                }
                reserve(&mut report.masks, 1, LIMITS.output, "output limit")?;
                report.masks.push(mask);
                mask.count_ones() as i32
            }
            Gate::Fork(op, ref range) => {
                let ids = &dag.arcs[range.clone()];
                let child = |i: u32| &before[i as usize * words..][..words];
                block.copy_from_slice(child(ids[0]));
                for &id in &ids[1..] {
                    let source = child(id);
                    match op {
                        Join::Pick => {
                            for j in 0..words {
                                block[j] |= source[j];
                            }
                        }
                        Join::All => {
                            for j in 0..words {
                                block[j] &= source[j];
                            }
                        }
                    }
                }
                work.calls += words * ids.len();
                for (h, &w) in block.iter().enumerate() {
                    if w == 0 {
                        continue;
                    }
                    let mut top = maximal(w);
                    let mut missing = (words - 1) ^ h;
                    while missing > 0 && top != 0 {
                        top &= !block[h | (1 << missing.trailing_zeros())];
                        missing &= missing - 1;
                        work.decode += 1;
                    }
                    if top != 0 {
                        reserve(
                            &mut report.masks,
                            top.count_ones() as usize,
                            LIMITS.output,
                            "output limit",
                        )?;
                        append_word(&mut report.masks, top, (h << 6) as u32);
                    }
                }
                width(&report, ids, op)
            }
        };
        record(&mut report, start, adaptive)?;
    }
    work.bytes = report.bytes() + bytes(&data);
    Ok((report, work))
}

fn unfactored(dag: &Dag) -> Result<(Report, Metrics)> {
    solve::<false>(dag, LIMITS, slots(dag))
}

type Method = fn(&Dag) -> Result<(Report, Metrics)>;

// Charge all methods for reading out every maximal mask, even shared ones.
// The sum is only a timing sink. Equality checks compare the complete rows.
fn consume(report: &Report) -> u64 {
    let mut total = 0;
    for (i, row) in report.rows.iter().enumerate() {
        total += (row.adaptive + 1) as u64;
        total += report.at(i).map(u64::from).sum::<u64>();
    }
    total
}

fn counters(label: &str, work: Metrics) {
    let Metrics {
        calls,
        hits,
        cells,
        decode,
        bytes,
    } = work;
    match label {
        "selected" if cells == 0 => println!("  {label} path=small bytes={bytes} expanded_masks={calls}"),
        "selected" => println!("  {label} path=diagram bytes={bytes} cells={cells} calls={calls} hits={hits} decode={decode}"),
        "explicit" => println!("  {label} bytes={bytes} candidates={calls} subset_tests={hits}"),
        "bitmap" | "one_word" => println!(
            "  {label} bytes={bytes} words={cells} child_words={calls} neighbor_reads={decode}"
        ),
        _ => println!(
            "  {label} bytes={bytes} cells={cells} calls={calls} hits={hits} decode={decode}"
        ),
    }
}

pub(super) fn time(name: &str, dag: &Dag) -> Result<()> {
    let (reference, _) = evaluate(dag)?;
    let methods: &[(&str, Method)] = if dag.bits <= 6 {
        &[
            ("explicit", explicit),
            ("bitmap", dense),
            ("diagram", diagram),
            ("one_word", evaluate),
        ]
    } else {
        &[
            ("explicit", explicit),
            ("bitmap", dense),
            ("no_pullout", unfactored),
            ("diagram", diagram),
            ("selected", evaluate),
        ]
    };
    let repeats = if dag.bits <= 6 && dag.gates.len() <= 1024 && dag.arcs.len() <= 4096 {
        128
    } else if dag.bits <= 16 && dag.gates.len() <= 64 && dag.arcs.len() <= 256 {
        8
    } else {
        1
    };
    println!(
        "{name} bits={} gates={} arcs={} menus={} final={} graph_bytes={} repeats={repeats}",
        dag.bits,
        dag.gates.len(),
        dag.arcs.len(),
        reference.emitted,
        reference.rows.last().unwrap().span.len,
        bytes(&dag.gates) + bytes(&dag.arcs)
    );
    let mut enabled = [true; 5];
    let mut times = [[0u128; 9]; 5];
    for pass in 0..=9 {
        'method: for shift in 0..methods.len() {
            let lane = (pass + shift) % methods.len();
            if !enabled[lane] {
                continue;
            }
            let (label, method) = methods[lane];
            let mut ns = 0;
            for trial in 0..repeats {
                let start = Instant::now();
                let (report, work) = match black_box(method(black_box(dag))) {
                    Err(err) if pass == 0 && trial == 0 && lane + 1 < methods.len() => {
                        println!("  {label} skipped ({err})");
                        enabled[lane] = false;
                        continue 'method;
                    }
                    other => other?,
                };
                black_box(consume(&report));
                ns += start.elapsed().as_nanos();
                menu_checks::same(&reference, &report);
                if pass == 0 && trial == 0 {
                    counters(label, work);
                }
            }
            if pass != 0 {
                times[lane][pass - 1] = ns / repeats;
            }
        }
    }
    for (lane, (label, _)) in methods.iter().enumerate() {
        if enabled[lane] {
            let batch = &mut times[lane];
            batch.sort_unstable();
            println!(
                "  {label} min/median/max ns {}/{}/{}",
                batch[0], batch[4], batch[8]
            );
        }
    }
    Ok(())
}

pub(super) fn sweep() -> Result<()> {
    use menu_checks::{cycle, markets};
    time("sparse", &markets(12, 1024, 3))?;
    time("busy", &markets(12, 1024, 1))?;
    time("repairs", &cycle(6, false, 32))?;
    time("adjacent", &cycle(8, false, 1))?;
    time("apart", &cycle(8, true, 1))?;
    time("wide", &cycle(16, false, 1))
}
