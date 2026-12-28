//! M7 D42. Offline authoring control for the Bronze Watch.
#![forbid(unsafe_code)]
mod bench;
mod direct;
mod solve;
#[cfg(test)]
mod tests;
use solve::{blackout, limit, repair, solve, stream, Panel, Scene, MAX};
use std::io::{self, BufRead};
use std::str::SplitWhitespace;

fn panel(words: &mut SplitWhitespace<'_>) -> Option<Panel> {
    let mut pair = || Some([words.next()?.parse().ok()?, words.next()?.parse().ok()?]);
    Some(Panel {
        center: pair()?,
        half: pair()?,
        velocity: pair()?,
        gear: pair()?,
    })
}

fn parse(words: &mut SplitWhitespace<'_>) -> Option<Scene> {
    let mut s = Scene {
        horizon: words.next()?.parse().ok()?,
        dwell: words.next()?.parse().ok()?,
        left: words.next()?.parse().ok()?,
        right: words.next()?.parse().ok()?,
        board: panel(words)?,
        count: words.next()?.parse().ok()?,
        ..Scene::default()
    };
    if s.count > MAX {
        return None;
    }
    for aperture in &mut s.slits[..s.count] {
        *aperture = (words.next()?.parse().ok()?, panel(words)?);
    }
    s.valid().then_some(s)
}

fn answer(mode: &str, line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    let s = parse(&mut words)?;
    let output = if mode == "--batch" {
        solve(&s).map_or_else(|| "NONE".into(), |(l, h)| format!("{l} {h}"))
    } else if mode == "--repair" {
        let range = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
        let mut edit = || {
            Some(repair::Edit {
                id: words.next()?.parse().ok()?,
                cap: words.next()?.parse().ok()?,
                cost: words.next()?.parse().ok()?,
            })
        };
        let edits = [edit()?, edit()?];
        if !repair::valid(&s, range, edits) {
            return None;
        }
        repair::solve(&s, range, edits).map_or_else(
            || "NONE".into(),
            |p| format!("{} {} {}", p.extra[0], p.extra[1], p.cost),
        )
    } else if mode == "--blackout" {
        let count: u16 = words.next()?.parse().ok()?;
        let mut intervals = Vec::new();
        for _ in 0..count {
            intervals.push((words.next()?.parse().ok()?, words.next()?.parse().ok()?));
        }
        let poses = blackout::solve(&s, &intervals)?;
        let mut bands = Vec::new();
        let mut start = None;
        for q in -127..=127 {
            if poses.has(q) {
                let first = *start.get_or_insert(q);
                if q == 127 || !poses.has(q + 1) {
                    bands.push(format!("{first} {q}"));
                    start = None;
                }
            }
        }
        if bands.is_empty() {
            "NONE".into()
        } else {
            bands.join(" ")
        }
    } else {
        let q: i8 = words.next()?.parse().ok()?;
        if q == -128 {
            return None;
        }
        if mode == "--limit" {
            let l = limit(&s, q);
            let mut out = format!(
                "{} {} {} {} {}",
                l.num,
                127 * l.den,
                u8::from(l.strict),
                l.pair[0],
                l.pair[1]
            );
            for g in &l.gear[..=s.count] {
                out.push_str(&format!(" {g}"));
            }
            out
        } else {
            let mut gear = [0; MAX + 1];
            for v in &mut gear[..=s.count] {
                *v = words.next()?.parse().ok()?;
                if !(-1000..=1000).contains(v) {
                    return None;
                }
            }
            if let Some(w) = direct::span(&s, q, &gear) {
                format!(
                    "{} {} {} {} {} {}",
                    w.lo.num,
                    w.lo.den,
                    u8::from(w.lo.closed),
                    w.hi.num,
                    w.hi.den,
                    u8::from(w.hi.closed)
                )
            } else {
                "NONE".into()
            }
        }
    };
    words.next().is_none().then_some(output)
}

const WATCH: &str = "60 12 230 230 1650 1400 60 60 0 20 0 150 2 \
                     4000 1650 2110 100 95 0 0 0 30 8000 1650 2050 100 190 0 0 0 20";

fn watch() -> Scene {
    parse(&mut WATCH.split_whitespace()).unwrap()
}

// Counter-based scene construction. The first quarter edits the two real
// apertures. The next half targets both passing and failing intersections.
// The final quarter covers wide signed velocities and horizon arithmetic.
fn trial(i: usize) -> Scene {
    let mut state = (i as u64 + 1) * 197;
    let mut roll = |n: i32| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((state >> 32) % n as u64) as i32
    };
    if i < 1024 {
        let mut s = watch();
        if i == 0 {
            return s;
        }
        s.right = roll(400) as u16;
        s.dwell = (1 + roll(25)) as u16;
        for (_, p) in &mut s.slits[..2] {
            p.half[1] += (roll(70) - 35) as i16;
            p.center[1] += (roll(300) - 150) as i16;
            p.gear[1] += (roll(30) - 15) as i16;
        }
        return s;
    }
    let wide = i >= 3072;
    let cap = if wide { 65535 } else { 120 };
    let mut s = Scene {
        count: if wide { 1 + i % MAX } else { 1 + i % 3 },
        horizon: (1 + roll(cap)) as u16,
        left: roll(482) as u16,
        right: roll(482) as u16,
        ..Scene::default()
    };
    s.dwell = (1 + roll(i32::from(s.horizon).min(if wide { cap } else { 15 }))) as u16;
    let mut panel = || {
        let mut lane = |c, w| {
            if wide {
                roll(65536) as i16
            } else {
                (c + roll(2 * w + 1) - w) as i16
            }
        };
        let center = [lane(1650, 50), lane(2000, 100)];
        let velocity = [lane(0, 3), lane(0, 6)];
        let gear = [lane(0, 20), lane(0, 35)];
        let half = [
            (1 + roll(if wide { 32767 } else { 200 })) as i16,
            (1 + roll(if wide { 32767 } else { 290 })) as i16,
        ];
        Panel {
            center,
            velocity,
            gear,
            half,
        }
    };
    s.board = panel();
    if !wide {
        s.board.half = [30, 40];
    }
    for j in 0..s.count {
        s.slits[j] = (2000 + ((j + 1) * 8000 / (s.count + 1)) as u16, panel());
    }
    s
}

fn differential() {
    let mut examined = 0;
    let mut covered = 0;
    for i in 0..4096 {
        let s = trial(i);
        let got = solve(&s);
        assert_eq!(got, stream::solve(&s), "stream at {i}");
        assert_eq!(
            blackout::solve(&s, &[]).unwrap(),
            got.map(blackout::Poses::from).unwrap_or_default()
        );
        if i == 0 {
            assert_eq!(got, Some((31, 62)));
        }
        for q in -127..=127 {
            let pass = got.is_some_and(|(lo, hi)| (lo..=hi).contains(&q));
            assert_eq!(pass, direct::guaranteed(&s, q), "direct at {i} q={q}");
            // Check the claimed limiting duration against its physical witness.
            let l = limit(&s, q);
            assert_eq!(pass, l.admits(s.dwell), "bound at {i} q={q}");
            let g = l.gear.map(|v| 1000 * i16::from(v));
            let w = direct::span(&s, q, &g);
            assert_eq!(
                w.is_some_and(|a| a.holds(s.dwell)),
                pass,
                "witness at {i} q={q}"
            );
            examined += 1;
            covered += usize::from(pass);
        }
    }
    assert!(covered > 10000 && covered < examined / 2);
    // A second differential fixes all gears and intersects physical
    // exposure against two real interruptions. Read every control.
    for i in 0..1024 {
        let mut s = trial(i);
        s.board.gear = [0; 2];
        for (_, p) in &mut s.slits[..s.count] {
            p.gear = [0; 2];
        }
        let a = (i % 24) as u16;
        let b = 30 + ((7 * i) % 29) as u16;
        let dark = [(a, a + 2), (b, b + 1)];
        let got = blackout::solve(&s, &dark).unwrap();
        for q in -127..=127 {
            assert_eq!(
                got.has(q),
                direct::lit(&s, q, &[0; MAX + 1], &dark),
                "two blackouts at {i} q={q}"
            );
        }
    }
    println!("D42 readable passed 4096 scenes, {examined} leans, Bronze Watch 31..62");
}

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => differential(),
        Some("--benchmark") if args.next().is_none() => bench::run(),
        Some(mode @ ("--batch" | "--actual" | "--limit" | "--blackout" | "--repair"))
            if args.next().is_none() =>
        {
            for line in io::stdin().lock().lines() {
                println!(
                    "{}",
                    answer(mode, &line.unwrap()).as_deref().unwrap_or("INVALID")
                );
            }
        }
        _ => {
            panic!("expected no arguments or --batch | --actual | --limit | --blackout | --repair | --benchmark")
        }
    }
}
