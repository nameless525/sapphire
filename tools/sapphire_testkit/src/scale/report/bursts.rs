//! Exit 12's workload proof. Powered reactions share the slots and the timing,
//! so a busy pool alone doesn't prove any death falls started.

use std::fmt::Write as _;

use super::{Log, Rounds, Run, Tier, pipeline_phases};

/// The district encounter plays 1,600 ticks. Even a shorter smoke request
/// finishes a lap, and Mobile-Low steps twice per frame.
const TICKS: u64 = 1600;
const TRIGGERS: [u64; 2] = [420, 900];

pub(super) fn check(log: &mut Log, run: &Run, tier: &Tier, frames: u32) {
    let errors = &mut log.burst_errors;
    if !run.args.windows(2).any(|args| args == ["--defeat-burst", "420,900"]) {
        errors.push("exit 12 requires --defeat-burst 420,900".into());
    }
    let cap = match tier.name.as_str() {
        "desktop-high" => 4,
        "desktop-low" | "mobile-high" => 2,
        "mobile-low" => 1,
        _ => {
            errors.push(format!("unknown death fall cap for {}", tier.name));
            return;
        }
    };
    let phases = pipeline_phases(run);
    let laps = (u64::from(frames) * u64::from(tier.steps)).div_ceil(TICKS);
    if log.bursts.len() as u64 != laps * phases.len() as u64 * TRIGGERS.len() as u64 {
        errors.push(format!("expected two defeat bursts in each of {laps} lap(s) per phase"));
    }
    for &phase in phases {
        for lap in 1..=laps {
            for trigger in TRIGGERS {
                let mut rows =
                    log.bursts.iter().filter(|b| b.phase == phase && b.lap == lap && b.trigger == trigger);
                let who = format!("{phase} lap {lap} defeat burst at {trigger}");
                let Some(b) = rows.next() else {
                    errors.push(format!("{who} missing"));
                    continue;
                };
                if rows.next().is_some() {
                    errors.push(format!("{who} repeated"));
                }
                if b.end != TICKS
                    || b.tick != trigger
                    || b.starts != cap
                    || b.held != cap
                    || b.refused == 0
                    || b.peak != cap
                    || b.lost != 0
                    || b.dropped != 0
                    || (trigger == TRIGGERS[0] && b.rested != cap)
                    || !b.active_p95_us.is_finite()
                    || b.active_p95_us <= 0.0
                {
                    errors.push(format!("{who} did not exercise {cap} death falls safely: {b:?}"));
                }
            }
        }
    }
}

pub(super) fn diagnostics(out: &mut String, rounds: &Rounds) {
    for round in &rounds.rounds {
        for b in &round.log.bursts {
            let _ = writeln!(
                out,
                "- r{} {} lap {} tick {}: death falls {} started, {} held, {} refused, {} rested, {} lost, {} ground dropped. Active frames' physical animation p95 {:.1} µs.",
                round.round,
                b.phase,
                b.lap,
                b.tick,
                b.starts,
                b.held,
                b.refused,
                b.rested,
                b.lost,
                b.dropped,
                b.active_p95_us
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scale::manifest::ScaleBench;

    #[test]
    fn every_phase_and_lap_needs_both_bursts_even_on_mobile_low() {
        let batch = ScaleBench::parse(include_str!("../../../../../bench/scale.ron")).unwrap();
        let run = batch.run("district-bursts").unwrap();
        for tier in &batch.tiers {
            let cap = match tier.name.as_str() {
                "desktop-high" => 4,
                "mobile-low" => 1,
                _ => 2,
            };
            let mut text = String::new();
            for phase in ["first", "cpu", "gpu"] {
                for lap in 1..=tier.steps {
                    for trigger in TRIGGERS {
                        writeln!(text, "x INFO sapphire::sandbox: defeat burst phase={phase} lap={lap} end=1600 trigger={trigger} tick={trigger} starts={cap} held={cap} refused=5 rested={cap} lost=0 dropped=0 peak={cap} active_p95_us=23").unwrap();
                    }
                }
            }
            let errors = |text: &str, run: &Run| {
                let mut log = Log::parse(text);
                check(&mut log, run, tier, 1600);
                log.burst_errors
            };
            assert!(errors(&text, run).is_empty());
            let short = text.lines().take(text.lines().count() - 1).collect::<Vec<_>>().join("\n");
            let missing = format!("gpu lap {} defeat burst at 900 missing", tier.steps);
            assert!(errors(&short, run).contains(&missing));
            for key in ["starts", "held", "peak", "rested", "lost", "dropped", "end", "tick"] {
                let bad = text.replacen(&format!("{key}="), &format!("{key}=99"), 1);
                assert!(!errors(&bad, run).is_empty(), "{key}");
            }
            assert!(!errors(&text.replace("refused=5", "refused=0"), run).is_empty());
            assert!(!errors(&text, batch.run("district-fight").unwrap()).is_empty());
        }
    }
}
