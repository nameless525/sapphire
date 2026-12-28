//! M6 step-end observation for ../test_m7_cue_empty.py --replay.
//! --axes selects the prerecorded actor 1 samples for test_m7_coop.py.
//! Allocations here are outside fixed steps. Nothing is presented.
use sapphire_core::{
    Name,
    alloc::{CountingAllocator, is_installed},
};
use sapphire_ecs::WorldClock;
use sapphire_gameplay::{CueQueue, replay::*};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{BufWriter, Write},
    path::Path,
};

#[global_allocator]
static GLOBAL: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);

fn main() {
    assert!(is_installed());
    let dir = Path::new("tests/replays");
    let checks = ChecksumFile::parse(
        &fs::read_to_string(dir.join(checksums_file_name(env::consts::ARCH))).unwrap(),
    )
    .unwrap();
    assert_eq!(checks.architecture(), env::consts::ARCH);
    let files: BTreeSet<_> = fs::read_dir(dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "sreplay"))
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(files, checks.names().map(str::to_owned).collect());
    assert_eq!(files.len(), 52);
    let mut out = BufWriter::new(std::io::stdout().lock());
    let axes = env::args().nth(1).as_deref() == Some("--axes");

    // Only the selectors of this pinned fixture. The real cue loader also
    // resolves the actions. Clip filtering and action fan-out are downstream.
    let table = fs::read_to_string("crates/sapphire_cues/default_cues.ron").unwrap();
    let rows = table.split_once("rows: [").unwrap().1.split_once("events: [").unwrap().0;
    let rows = rows.lines().map(|l| l.split("//").next().unwrap()).collect::<String>();
    for row in rows.split("cue: \"").skip(1) {
        let (name, tail) = row.split_once('"').unwrap();
        let weight = match tail.trim_start_matches(',').trim_start().strip_prefix("weight: Some(") {
            None => "-",
            Some(s) => s.split_once(')').unwrap().0,
        };
        if !axes {
            writeln!(out, "row {} {weight}", Name::new(name).as_u64()).unwrap();
        }
    }

    let mut ticks = 0;
    for name in checks.names() {
        let expected = checks.get(name).unwrap();
        let replay = Replay::decode(&fs::read(dir.join(format!("{name}.sreplay"))).unwrap()).unwrap();
        assert_eq!(replay.ticks(), expected.ticks());
        writeln!(out, "run {name} {}", expected.ticks()).unwrap();
        if axes {
            // Raw actor ID 1, before timeline holds. Omitted inputs are neutral.
            // No transfer of provenance, permissions or control ownership.
            for input in replay.actions() {
                let a = input.iter().find(|(id, _)| id.raw() == 1).map(|(_, a)| a).unwrap_or_default();
                writeln!(out, "{} {} {}", a.buttons.bits(), a.stick.x(), a.stick.y()).unwrap();
            }
        }
        let mut player = Player::new(replay, &sapphire_replay::SCENARIOS).unwrap();
        let mut start = player.simulation().world().resource::<WorldClock>().0.now().as_subticks();
        while player.step() {
            let t = player.trail().ticks();
            let sim = player.simulation();
            assert_eq!(sim.tick(), u64::from(t));
            assert_eq!(sim.world().resource::<CueQueue>().dropped(), 0);
            if axes {
                continue;
            }
            let end = sim.world().resource::<WorldClock>().0.now().as_subticks();
            writeln!(out, "{t} {start} {end} {} {}", player.trail().end(), sim.cues().len()).unwrap();
            start = end;
            for e in sim.cues() {
                assert_eq!(e.tick, sim.tick());
                write!(out, "{} {} {} {}", e.actor.raw(), e.cue.as_u64(),
                       e.local_time.as_subticks(), e.move_time.as_subticks()).unwrap();
                if let Some(h) = e.hit {
                    write!(out, " {} {} {} {} {} {} {} {} {} {} {} {} {}", h.outcome as u8,
                           h.target.raw(), h.point.x.to_bits(), h.point.y.to_bits(), h.point.z.to_bits(),
                           h.normal.x.to_bits(), h.normal.y.to_bits(), h.normal.z.to_bits(),
                           h.damage, h.poise, h.hitstop, h.hurtbox, h.weight as u8).unwrap();
                }
                writeln!(out).unwrap();
            }
        }
        let played = player.finish();
        played.allocation_gate().unwrap();
        assert_eq!(played.trail.ticks(), expected.ticks());
        assert_eq!(expected.first_difference(&played.trail), None);
        ticks += played.trail.ticks();
    }
    assert_eq!(ticks, 90558);
    out.flush().unwrap();
}
