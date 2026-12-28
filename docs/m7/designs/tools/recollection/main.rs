//! D30 / D37. A conditional reading of a maker's voluntary reports.
#![forbid(unsafe_code)]

use std::io::{self, Read};

mod bench;
mod check;
mod scalar;
mod tape;

use tape::{Error, Tape};

fn decimal<T: std::str::FromStr>(field: Option<&str>) -> Option<T> {
    let s = field?;
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

// Diagnostic readback. Limit the entire input and validate it before printing.
// Fixed-width hexadecimal strings preserve every mask in JSON readers.
fn readback() -> Option<()> {
    const MAX: usize = 1 << 20;
    let mut data = String::new();
    io::stdin()
        .take((MAX + 1) as u64)
        .read_to_string(&mut data)
        .ok()?;
    if data.is_empty() || !data.is_ascii() || data.len() > MAX {
        return None;
    }
    let mut rows = Vec::new();
    for line in data.lines() {
        if rows.len() == 8192 {
            return None;
        }
        let mut fields = line.split_ascii_whitespace();
        let t = Tape {
            length: decimal(fields.next())?,
            released: decimal(fields.next())?,
            cross: decimal(fields.next())?,
            heard: decimal(fields.next())?,
        };
        if fields.next().is_some() {
            return None;
        }
        match t.analyze() {
            Ok(a) => rows.push(format!(
                r#"{{"forced":"{:016x}","basis":"{:016x}","needed":"{:016x}"}}"#,
                a.forced, a.basis, a.needed
            )),
            Err(Error::InvalidTape) => return None,
            Err(Error::Contradiction) => rows.push("null".to_string()),
        }
    }
    println!("[{}]", rows.join(","));
    Some(())
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, None) => check::run(),
        (Some(flag), None) if flag == "--bench" => bench::run(),
        (Some(flag), None) if flag == "--json" => {
            if readback().is_none() {
                eprintln!("Invalid recollection input");
                std::process::exit(2);
            }
        }
        _ => {
            eprintln!("Expected no arguments, --json or --bench");
            std::process::exit(2);
        }
    }
}
