//! Text input for offline differentials only. One case per line.
use crate::plan::{Offer, Rider, Tick, CELLS, EMPTY, HORIZON, N};
use std::fmt::Write;
use std::io::{self, BufRead};
use std::str::{FromStr, SplitAsciiWhitespace};

fn read<T: FromStr>(it: &mut SplitAsciiWhitespace<'_>) -> Option<T> {
    it.next()?.parse().ok()
}

pub fn line(mode: &str, input: &str) -> Option<String> {
    let mut it = input.split_ascii_whitespace();
    let sizes: [usize; 2] = [read(&mut it)?, read(&mut it)?];
    let holds = read(&mut it)?;
    let duration = read(&mut it)?;
    let mut queues = [Vec::new(), Vec::new()];
    let mut id = 0;
    for (queue, n) in queues.iter_mut().zip(sizes) {
        if n > N {
            return None;
        }
        for _ in 0..n {
            id += 1;
            queue.push(Rider {
                id,
                ticket: read(&mut it)?,
                release: read(&mut it)?,
                deadline: read(&mut it)?,
                lag: read(&mut it)?,
            });
        }
    }
    let mut cells = vec![EMPTY; CELLS];
    let plan = Offer {
        lines: [&queues[0], &queues[1]],
        holds,
        duration,
    }
    .compile(&mut cells)
    .ok()?;
    let mut out = String::new();
    if mode == "--explain" {
        if it.next().is_some() {
            return None;
        }
        return Some(crate::explain::describe(&plan));
    } else if mode == "--oracle" {
        for k in 0..=holds {
            for i in 0..=sizes[0] {
                for j in 0..=sizes[1] {
                    let [b, l, r] = plan.bounds([i, j], k)?;
                    write!(out, "{b} {l} {r} ").ok()?;
                }
            }
        }
    } else {
        let count: usize = read(&mut it)?;
        if count > holds {
            return None;
        }
        let mut requests = Vec::with_capacity(count);
        for _ in 0..count {
            let at: Tick = read(&mut it)?;
            if !(0..=HORIZON).contains(&at) || requests.last().is_some_and(|&t| t > at) {
                return None;
            }
            requests.push(at);
        }
        let mut times = Vec::new();
        if mode == "--sample" {
            let n: usize = read(&mut it)?;
            if n > 256 {
                return None;
            }
            for _ in 0..n {
                times.push(Tick::from(read::<u16>(&mut it)?));
            }
        } else if mode != "--trace" {
            return None;
        }
        if let Some(mut gate) = plan.start() {
            let mut pending = requests.into_iter().peekable();
            while let Some(next) = gate.peek() {
                if let Some(t) = pending.next_if(|&t| t <= next.start) {
                    gate.request(t, duration).ok()?;
                } else {
                    gate.commit(next).ok()?;
                    if mode == "--trace" {
                        write!(out, "{} {} ", next.ticket, next.start).ok()?;
                    }
                }
            }
            let mut poses = [(0, 0); 2 * N];
            for at in times {
                let count = gate.frame(at, &mut poses)?;
                for (x, z) in &poses[..count] {
                    write!(out, "{x} {z} ").ok()?;
                }
            }
        } else {
            out.push_str("DENY");
        }
    }
    if it.next().is_some() {
        return None;
    }
    if out.ends_with(' ') {
        out.pop();
    }
    Some(out)
}

pub fn run(mode: &str) -> Result<(), &'static str> {
    for case in io::stdin().lock().lines() {
        let output = line(mode, &case.map_err(|_| "invalid input")?).ok_or("invalid gate case")?;
        println!("{output}");
    }
    Ok(())
}
