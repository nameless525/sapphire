//! Timed arms get identical prepared inputs. Validation uses an independent
//! face sweep at every opening. No timing value is an admission threshold.

use super::transport::{limits, sources, still};
use super::{reference, visit, Mask, Mode, Plane, Wind};
use std::{hint::black_box, time::Instant};

const VISITS: usize = 64;
const REPEATS: usize = 64;
const ROUNDS: usize = 16;

struct Turn {
    wind: Wind,
    weather: Mask,
    writes: Vec<(usize, i16)>,
}

struct Trace {
    name: &'static str,
    initial: Plane,
    turns: Vec<Turn>,
}

fn trace(name: &'static str) -> Trace {
    let mut state = 0x7455_2048u32;
    let mut draw = |n: u32| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state % n) as i16
    };
    let mut initial = match name {
        "bronze" => {
            let mut p = [0; 1024];
            (p[0], p[2], p[32]) = (127, 62, 124);
            p
        }
        "vent" => [0; 1024],
        "gust" => [40; 1024],
        "packed" | "hole" => [124; 1024],
        "pocket" => [127; 1024],
        "haze" => std::array::from_fn(|_| draw(43) as i8 - 21),
        "breeze" | "storm" => std::array::from_fn(|_| (draw(255) - 127) as i8),
        _ => unreachable!(),
    };
    if name == "hole" {
        initial[1023] = 123;
    } else if name == "pocket" {
        initial[1023] = 0;
    }
    let mut wind = [[64, 64]; 256];
    let turns = (0..VISITS)
        .map(|t| {
            let mut writes = Vec::new();
            let mut weather = Mask::EMPTY;
            match name {
                "vent" if t % 4 == 0 => writes.push((1023, 63)),
                "gust" if t % 8 == 1 => {
                    let i = (t * 37) & 255;
                    wind[i][0] = -127;
                    weather.gust(i);
                }
                "packed" | "hole" | "pocket" | "haze" | "breeze" | "storm" => {
                    let mut component = || match name {
                        "breeze" => (draw(134) - 66) as i8,
                        "haze" => draw(13) as i8 - 6,
                        _ => (draw(255) - 127) as i8,
                    };
                    wind = std::array::from_fn(|_| [component(), component()]);
                    weather = Mask::FULL;
                }
                _ => {}
            }
            Turn {
                wind,
                weather,
                writes,
            }
        })
        .collect();
    Trace {
        name,
        initial,
        turns,
    }
}

const SCENES: [&str; 9] = [
    "bronze", "vent", "gust", "breeze", "storm", "haze", "packed", "pocket", "hole",
];

// Extra strong control for the uniform scripts only. Each source has at
// most one downstream neighbor per axis. It needs neither masks nor a total.
fn uniform(old: &Plane, new: &mut Plane, wind: &Wind) {
    *new = *old;
    let [x, y] = wind[0].map(|v| i16::from(v).clamp(-64, 64));
    for i in 0..1024 {
        let q = i16::from(old[i]);
        if q.abs() < 2 {
            continue;
        }
        let east = (i & !31) | ((i + if x < 0 { 31 } else { 1 }) & 31);
        let south = (i + if y < 0 { 992 } else { 32 }) & 1023;
        for (j, speed) in [(east, x), (south, y)] {
            let ask = q.abs() * speed.abs() / 128;
            let room = (127 - q.signum() * i16::from(old[j])) / 4;
            let sent = (q.signum() * ask.min(room)) as i8;
            new[i] -= sent;
            new[j] += sent;
        }
    }
}

fn arms(track: &Trace) -> Vec<Option<Mode>> {
    let mut modes = vec![
        Some(Mode::Limiter),
        Some(Mode::Dense),
        Some(Mode::Weather),
        Some(Mode::Square),
        Some(Mode::Axial),
        Some(Mode::Donors),
        Some(Mode::Holes),
    ];
    if track
        .turns
        .iter()
        .all(|t| t.wind.iter().all(|v| *v == t.wind[0]))
    {
        modes.push(None);
    }
    modes
}

#[derive(Default)]
struct Work {
    destinations: u32,
    donors: u32,
}

fn run<const VERIFY: bool>(track: &Trace, arm: Option<Mode>) -> Work {
    let mut work = Work::default();
    let mut current = track.initial;
    let mut stage = [0; 1024];
    let (mut old, mut new) = (&mut current, &mut stage);
    let mut due = Mask::FULL;
    for turn in &track.turns {
        if matches!(arm, Some(Mode::Square | Mode::Axial)) {
            due.merge(turn.weather);
        }
        if VERIFY {
            let asked = due.including(&turn.writes);
            if arm == Some(Mode::Donors) {
                work.destinations += 1024;
                work.donors += 4 * asked.count();
            } else if arm == Some(Mode::Holes) {
                work.destinations += 1024;
                work.donors += 4 * asked.donor_count();
            } else {
                work.destinations += 4 * asked.count();
                if !(matches!(arm, Some(Mode::Axial | Mode::Weather))
                    && asked == Mask::FULL
                    && still(old, limits(&turn.wind).0))
                {
                    work.donors += 4 * asked.donor_count();
                }
            }
        }
        if let Some(mode) = arm {
            due = visit(mode, old, new, &turn.wind, due, &turn.writes);
        } else {
            uniform(old, new, &turn.wind);
            sources(new, &turn.writes);
        }
        if VERIFY {
            let mut expected = reference(old, &turn.wind);
            sources(&mut expected, &turn.writes);
            assert_eq!(new, &expected, "{} {arm:?}", track.name);
        }
        black_box(&*new);
        black_box(&due);
        std::mem::swap(&mut old, &mut new);
    }
    work
}

pub fn check() {
    for name in SCENES {
        let track = trace(name);
        for arm in arms(&track) {
            run::<true>(&track, arm);
        }
    }
}

pub fn measure() {
    println!("visits={VISITS} repeats={REPEATS} rounds={ROUNDS} ns/visit");
    println!("scene arm destinations donors median samples");
    for name in SCENES {
        let track = trace(name);
        let modes = arms(&track);
        let n = modes.len();
        let work: Vec<_> = modes.iter().map(|&m| run::<true>(&track, m)).collect();
        let mut times = vec![[0f64; ROUNDS]; n];
        // Rotate first arm and alternate direction. Discard one warm round.
        for round in 0..=ROUNDS {
            for j in 0..n {
                let i = (round + if round % 2 == 0 { j } else { n - j }) % n;
                let begin = Instant::now();
                for _ in 0..REPEATS {
                    run::<false>(black_box(&track), black_box(modes[i]));
                }
                let ns = begin.elapsed().as_nanos() as f64 / (REPEATS * VISITS) as f64;
                if round != 0 {
                    times[i][round - 1] = ns;
                }
            }
        }
        for (i, m) in modes.iter().enumerate() {
            let mut sorted = times[i];
            sorted.sort_by(f64::total_cmp);
            let median = (sorted[ROUNDS / 2 - 1] + sorted[ROUNDS / 2]) * 0.5;
            let label = m.map_or("Uniform".into(), |a| format!("{a:?}"));
            print!(
                "{name} {label} {} {} {median:.1}",
                work[i].destinations, work[i].donors
            );
            for t in times[i] {
                print!(" {t:.1}");
            }
            println!();
        }
    }
}
