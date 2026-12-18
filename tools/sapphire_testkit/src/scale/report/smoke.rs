//! The short run proves the launcher and log readers work. A smoke unit can
//! finish before a subject appears, and its timings have no quiet window.

use std::fmt::Write as _;
use std::path::Path;

use super::{Entry, Log, Read, Run, ScaleBench, Status, Unit, pipeline_phases};
use crate::scale::manifest::SMOKE;

fn schema(run: &Run, log: &Log) -> Vec<String> {
    let mut problems = Vec::new();
    let timing = |phase: &str, row: &str, plain: &str| {
        if log.plain_bench {
            return log.fields.get(plain).is_some_and(|v| v.is_finite() && *v >= 0.0);
        }
        matches!(log.timed(phase, row), Some(Entry::Read(t)) if t.p95.is_finite() && t.p95 >= 0.0)
    };
    for read in &run.read {
        let present = match read {
            Read::Cpu => timing("cpu", "cpu frame", "cpu_us_p50"),
            Read::Gpu => timing("gpu", "gpu frame", "gpu_frame_us"),
            Read::Counts | Read::Cast => !log.counted.is_empty(),
            Read::Streaming => !log.waits.is_empty() || log.streaming_cpu.is_some(),
            Read::Memory => !log.memory.is_empty(),
            Read::Trips => !log.trips.is_empty(),
            Read::Pipelines => {
                problems.extend(log.pipeline_schema(pipeline_phases(run)));
                continue;
            }
        };
        if !present {
            problems.push(format!("missing or unreadable {read:?} records"));
        }
    }
    problems
}

pub(in crate::scale) fn report(
    out: &mut String,
    failures: &mut Vec<String>,
    manifest: &ScaleBench,
    logs: &Path,
    units: &[Unit],
    preset: &str,
) {
    let _ = writeln!(
        out,
        "Smoke check of the {preset} district at {}. Up to {} frames requested per phase. Replays complete whole laps. Diagnostic only. Performance and reference verdicts skipped.\n",
        SMOKE.size, SMOKE.frames
    );
    let mut completed = 0;
    for unit in units {
        let Some(status) = Status::read(logs, &unit.name) else { continue };
        let run = &manifest.runs[unit.run];
        let mut work = String::new();
        let problems = if status.complete() {
            match Status::checked_log(logs, &unit.name) {
                Ok(text) => {
                    let log = Log::parse(&text);
                    for (phase, actual) in &log.work {
                        let _ = write!(
                            work,
                            " ({phase}: {} requested, {} laps, {} steps, {} draws)",
                            actual.requested, actual.laps, actual.steps, actual.drawn
                        );
                    }
                    schema(run, &log)
                }
                Err(error) => vec![error.to_string()],
            }
        } else {
            vec![status.describe()]
        };
        if problems.is_empty() {
            if work.is_empty() {
                let requested = manifest.frames(run, &manifest.tiers[unit.tier], Some(SMOKE));
                let _ = write!(work, " ({requested} requested)");
            }
            let _ = writeln!(out, "- {}{work}: log read", unit.name);
            completed += 1;
        } else {
            let why = format!("{}: {}", unit.name, problems.join(", "));
            let _ = writeln!(out, "- **Fail:** {why}");
            failures.push(why);
        }
    }
    let _ = writeln!(out, "\n{completed} of {} logs read.", units.len());
    if completed == 0 {
        failures.push("no completed smoke logs read".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_needs_readable_records_but_judges_no_cost() {
        let batch = ScaleBench::parse(include_str!("../../../../../bench/scale.ron")).unwrap();
        let run = batch.run("fight-ships").unwrap();
        let mut log = String::new();
        for phase in ["first", "cpu", "gpu"] {
            writeln!(log, "x INFO sandbox: fight pipelines phase={phase} first_use=4 frame_thread=2 frame_waits=1 rebuilt=5").unwrap();
            writeln!(log, "x INFO sandbox: fight row phase={phase} row=\"{phase} frame\" p50_us=100000 p95_us=100000 p99_us=100000 worst_us=100000").unwrap();
        }
        writeln!(log, "x INFO sandbox: count row phase=cpu row=triangles p50=1 p95=1 worst=1").unwrap();
        assert!(schema(run, &Log::parse(&log)).is_empty());
        for bad in [log.replace("p95_us=100000", "p95_us=x"), log.replace(" rebuilt=5", ""), String::new()] {
            assert!(!schema(run, &Log::parse(&bad)).is_empty());
        }
    }
}
