//! Offline M7 D26 transport and Bronze Watch differential controls.
#![forbid(unsafe_code)]

mod bench;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tiles;
mod transport;

use std::io::{self, Read, Write};
use transport::{visit, Mask, Mode, Plane, Wind};

// Independent face traversal. Rebuild the donor total for each flowing
// face in wide arithmetic. Do not use the optimized wind or block logic.
fn reference(old: &Plane, wind: &Wind) -> Plane {
    fn step(i: usize, axis: usize, displacement: usize) -> usize {
        if axis == 0 {
            i / 32 * 32 + (i + displacement) % 32
        } else {
            (i + 32 * displacement) % 1024
        }
    }
    let velocity = |i: usize, j: usize, axis: usize| {
        let sample = |u: usize| i32::from(wind[(u / 32) / 2 * 16 + (u % 32) / 2][axis]);
        (sample(i) + sample(j)).div_euclid(2).clamp(-64, 64)
    };
    let mut delta = [0i32; 1024];
    for i in 0..1024 {
        for axis in 0..2 {
            let j = step(i, axis, 1);
            let speed = velocity(i, j, axis);
            let (d, r) = if speed > 0 { (i, j) } else { (j, i) };
            let q = i32::from(old[d]);
            let mut m = q.abs() * speed.abs() / 128;
            if m == 0 {
                continue;
            }
            let mut out = 0;
            for a in 0..2 {
                let p = velocity(d, step(d, a, 1), a).max(0);
                let n = -velocity(d, step(d, a, 31), a).min(0);
                out += q.abs() * p / 128 + q.abs() * n / 128;
            }
            if out > q.abs() {
                m = m * q.abs() / out;
            }
            let value = i32::from(old[r]);
            let free = if q > 0 { 127 - value } else { 127 + value };
            let packet = q.signum() * m.min(free / 4);
            delta[d] -= packet;
            delta[r] += packet;
        }
    }
    std::array::from_fn(|i| {
        let value = i32::from(old[i]) + delta[i];
        assert!((-127..=127).contains(&value));
        value as i8
    })
}

fn bronze() {
    let flow = [[64, 64]; 256];
    for smoke in 0..=127i8 {
        let mut plane = [0; 1024];
        (plane[0], plane[2], plane[32]) = (127, smoke, 124);
        let mut due = Mask::FULL;
        let mut donors = Mask::FULL;
        let mut out = [0; 1024];
        for visit_id in 1..=4 {
            let expected = reference(&plane, &flow);
            due = visit(Mode::Axial, &plane, &mut out, &flow, due, &[]);
            assert_eq!(out, expected);
            donors = visit(Mode::Donors, &plane, &mut out, &flow, donors, &[]);
            assert_eq!(out, expected);
            if visit_id == 1 {
                assert_eq!(out[..3], [96, 31, (smoke % 2).max(smoke - 62)]);
            } else {
                assert!(out[32..35].iter().map(|&q| i16::from(q)).sum::<i16>() < 128);
            }
            std::mem::swap(&mut plane, &mut out);
        }
    }
}

// Trusted local test protocol. Frames do not share state. A malformed or
// truncated request fails the whole invocation, discard any earlier bytes.
fn cases(mut input: impl Read, mut output: impl Write) -> io::Result<()> {
    let mut count = [0u8; 1];
    while input.read(&mut count)? != 0 {
        if count[0] == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "empty case"));
        }
        let mut initial = [0u8; 1024];
        input.read_exact(&mut initial)?;
        let mut old = initial.map(|v| (v as i8).max(-127));
        let mut wind = [[0; 2]; 256];
        let mut due = Mask::FULL;
        let mut donors = Mask::FULL;
        let mut new = [0; 1024];
        let mut other = [0; 1024];
        for _ in 0..count[0] {
            let mut raw = [0u8; 512];
            input.read_exact(&mut raw)?;
            let mut changed = Mask::EMPTY;
            for (i, pair) in raw.chunks_exact(2).enumerate() {
                let flow = [(pair[0] as i8).max(-127), (pair[1] as i8).max(-127)];
                if flow != wind[i] {
                    changed.gust(i);
                    wind[i] = flow;
                }
            }
            due.merge(changed);
            due = visit(Mode::Axial, &old, &mut new, &wind, due, &[]);
            donors = visit(Mode::Donors, &old, &mut other, &wind, donors, &[]);
            assert_eq!(new, other);
            output.write_all(&new.map(|q| q as u8))?;
            std::mem::swap(&mut old, &mut new);
        }
    }
    output.flush()
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, None) => {
            bronze();
            bench::check();
            println!("D26 field transport passed");
            Ok(())
        }
        (Some(arg), None) if arg == "--cases" => {
            cases(io::stdin().lock(), io::BufWriter::new(io::stdout().lock()))
        }
        (Some(arg), None) if arg == "--benchmark" => {
            bench::measure();
            Ok(())
        }
        _ => {
            eprintln!("usage: field [--cases | --benchmark]");
            std::process::exit(2);
        }
    }
}
