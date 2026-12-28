//! M7 offline service-bell checks. Build with rustc --edition=2021.
//! See solver.md for the protocol and resource limits.
#![forbid(unsafe_code)]

mod bench;
mod checks;
pub mod solver;

use solver::{
    analyze, buffer, sensitivity, Choice, Effect, Report, MAX_BELLS, MAX_OPTIONS, MAX_RESIDENTS,
};
use std::io::{self, BufRead, Write};
use std::str::{Lines, SplitAsciiWhitespace};

type Result<T> = std::result::Result<T, &'static str>;
const MAX_INPUT: usize = 64 << 20;
const MAX_CASES: usize = 1 << 16;

fn decimal(row: &mut SplitAsciiWhitespace<'_>) -> Result<u32> {
    let token = row.next().ok_or("missing field")?;
    if !token.bytes().all(|ch| ch.is_ascii_digit()) {
        return Err("expected unsigned decimal");
    }
    token.parse().map_err(|_| "number out of range")
}

fn line<'a>(lines: &mut Lines<'a>) -> Result<SplitAsciiWhitespace<'a>> {
    Ok(lines.next().ok_or("missing row")?.split_ascii_whitespace())
}

fn end(mut row: SplitAsciiWhitespace<'_>) -> Result<()> {
    if row.next().is_some() {
        return Err("trailing field");
    }
    Ok(())
}

fn triple(lines: &mut Lines<'_>) -> Result<(u32, u32, u32)> {
    let mut row = line(lines)?;
    let values = (decimal(&mut row)?, decimal(&mut row)?, decimal(&mut row)?);
    end(row)?;
    Ok(values)
}

struct Row {
    report: Report,
    effects: Option<Vec<Effect>>,
}

impl Row {
    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        let r = &self.report;
        let w = r.peak;
        write!(
            out,
            "{} {} {} {} {} {}",
            w.deficit(),
            w.first,
            w.last,
            w.demand,
            w.seats,
            r.minimum
        )?;
        for x in &r.added {
            write!(out, " {x}")?;
        }
        write!(out, " {}", r.packing.len())?;
        for w in &r.packing {
            write!(out, " {} {} {}", w.first, w.last, w.deficit())?;
        }
        write!(out, " ")?;
        for safe in r.safe_bells() {
            out.write_all(if safe { b"1" } else { b"0" })?;
        }
        if let Some(effects) = &self.effects {
            for e in effects {
                write!(out, " {} {}", e.useful, e.with_ticket)?;
            }
        }
        writeln!(out)
    }
}

// Keep completed rows until the whole batch has passed, including EOF.
fn batch(text: &str, detailed: bool) -> Result<Vec<Row>> {
    if text.len() > MAX_INPUT || !text.is_ascii() {
        return Err("input size or encoding");
    }
    let mut lines = text.lines();
    let mut header = line(&mut lines)?;
    if header.next() != Some("m7-bells") || header.next() != Some("1") {
        return Err("wrong format or version");
    }
    let q = decimal(&mut header)? as usize;
    end(header)?;
    if !(1..=MAX_CASES).contains(&q) {
        return Err("case count");
    }
    let mut rows = buffer(q)?;
    let (mut bells, mut residents, mut options) = (MAX_BELLS, MAX_RESIDENTS, MAX_OPTIONS);
    for _ in 0..q {
        let (b, r, m) = triple(&mut lines)?;
        let (b, m) = (b as usize, m as usize);
        if b == 0 || b > bells || r as usize > residents || m > options {
            return Err("batch limits");
        }
        bells -= b;
        residents -= r as usize;
        options -= m;

        let mut seats = line(&mut lines)?;
        let mut cap = buffer(b)?;
        for _ in 0..b {
            cap.push(decimal(&mut seats)?);
        }
        end(seats)?;
        let mut choices = buffer(m)?;
        for _ in 0..m {
            let (resident, first, last) = triple(&mut lines)?;
            choices.push(Choice {
                resident,
                first,
                last,
            });
        }
        let (report, effects) = if detailed {
            let (report, effects) = sensitivity(&cap, r, &choices)?;
            (report, Some(effects))
        } else {
            (analyze(&cap, r, &choices)?, None)
        };
        rows.push(Row { report, effects });
    }
    if lines.next().is_some() {
        return Err("trailing line");
    }
    Ok(rows)
}

fn read(mut source: impl BufRead, limit: usize) -> Result<Vec<u8>> {
    let mut input = Vec::new();
    loop {
        let chunk = source.fill_buf().map_err(|_| "stdin")?;
        let n = chunk.len();
        if n == 0 {
            return Ok(input);
        }
        if n > limit - input.len() {
            return Err("input limit");
        }
        if n > input.capacity() - input.len() {
            let size = (input.len() + n).next_power_of_two().min(limit);
            input
                .try_reserve_exact(size - input.len())
                .map_err(|_| "allocation failed")?;
        }
        input.extend_from_slice(chunk);
        source.consume(n);
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if args.next().is_none() {
        match mode.as_deref() {
            None => {
                checks::check();
                return Ok(());
            }
            Some(arg) if arg == "--cases" || arg == "--effects" => {
                let input = read(io::stdin().lock(), MAX_INPUT)?;
                let text = std::str::from_utf8(&input).map_err(|_| "invalid encoding")?;
                let rows = batch(text, arg == "--effects")?;
                let mut out = io::BufWriter::new(io::stdout().lock());
                for row in rows {
                    row.write(&mut out).map_err(|_| "stdout")?;
                }
                return out.flush().map_err(|_| "stdout");
            }
            Some(arg) if arg == "--bench" => return bench::run(),
            _ => (),
        }
    }
    Err("usage: bells [--cases | --effects | --bench]")
}

fn main() {
    if let Err(message) = run() {
        eprintln!("bells: {message}");
        std::process::exit(2);
    }
}
