//! Build as tools/sapphire_replay/src/bin/hook_counts.rs in a private M6 export.
//! Host gate and hook VM counters are disjoint on targets with native thread-local storage.
//! All reads and printing here are outside the fixed step.
use sapphire_core::alloc::{CountingAllocator, PER_THREAD_COUNTS, is_installed};
use sapphire_gameplay::replay::{
    ChecksumFile, Player, Replay, checksums_file_name, document::ScenarioReads,
};
use sapphire_script::{
    ScriptHost, ScriptStats,
    scenarios::{SCRIPTS, document_of},
};
use std::{collections::BTreeSet, env, fs, path::Path};

#[global_allocator]
static GLOBAL: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);

fn stats(player: &Player) -> Option<ScriptStats> {
    player
        .simulation()
        .world()
        .get_resource::<ScriptHost>()
        .map(|h| h.stats())
}

// A recording's basename need not be the scenario it plays. Resolve the one
// bound chunk from the scenario registry or the document's enemy roster.
fn binding(scenario: &str) -> &'static str {
    if let Some(entry) = SCRIPTS.iter().find(|entry| entry.scenario == scenario) {
        return entry.path;
    }
    let scripts = document_of(scenario).unwrap().scripts().unwrap();
    assert_eq!(scripts.len(), 1, "ambiguous script owner for {scenario}");
    scripts[0].path
}

fn main() {
    assert!(is_installed());
    assert!(PER_THREAD_COUNTS);
    let mut full = Vec::new();
    println!(
        "pin={} arch={} mode={}",
        env!("M7_ENGINE_PIN"),
        env::consts::ARCH,
        env!("M7_VARIANT")
    );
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
    let mut scenarios = BTreeSet::new();
    let (mut count, mut ticks, mut host, mut vm, mut bytes, mut hooks, mut num, mut collect) =
        (0, 0, 0, 0, 0, 0, 0, 0);
    for name in checks.names() {
        let expected = checks.get(name).unwrap();
        let replay =
            Replay::decode(&fs::read(dir.join(format!("{name}.sreplay"))).unwrap()).unwrap();
        let scenario = replay.scenario().to_owned();
        scenarios.insert(scenario.clone());
        let mut player = Player::new(replay, &sapphire_replay::SCENARIOS).unwrap();
        let before = stats(&player);
        let mut prev = before;
        while player.step() {
            let now = stats(&player);
            assert_eq!(prev.is_some(), now.is_some());
            if let (Some(a), Some(b)) = (prev, now) {
                let calls = b.script_allocations - a.script_allocations;
                let alloc_bytes = b.script_bytes - a.script_bytes;
                let n = b.hooks_fired - a.hooks_fired;
                if calls > 0 {
                    assert!(n > 0);
                    println!(
                        "allocation {name} tick={} hooks={n} vm={calls} bytes={alloc_bytes}",
                        player.trail().ticks()
                    );
                }
            }
            prev = now;
        }
        if let (Some(old), Some(new)) = (before, prev) {
            assert_eq!(
                (
                    new.hooks_failed,
                    new.hooks_skipped,
                    new.hooks_over_budget,
                    new.commands_discarded
                ),
                (0, 0, 0, 0)
            );
            assert_eq!(old.worst_hook_allocations, 0);
            let host = player
                .simulation()
                .world()
                .get_resource::<ScriptHost>()
                .unwrap();
            let path = binding(&scenario);
            assert!(
                host.source_names()
                    .eq(Path::new(path).file_name().unwrap().to_str())
            );
            assert!(host.last_error().is_none());
            let f = new.hooks_fired - old.hooks_fired;
            let a = new.script_allocations - old.script_allocations;
            let b = new.script_bytes - old.script_bytes;
            let gc = new.collections - old.collections;
            println!(
                "{name} hooks={f} vm={a} bytes={b} collections={gc} worst={} scenario={scenario} script={}",
                new.worst_hook_allocations, path
            );
            vm += a;
            bytes += b;
            hooks += f;
            num += 1;
            collect += gc;
        }
        let played = player.finish();
        played.allocation_gate().unwrap();
        assert_eq!(played.trail.ticks(), expected.ticks());
        assert_eq!(expected.first_difference(&played.trail), None);
        // The archive keeps only 16 bits between checkpoints. Also compare
        // every full checksum, including tick zero, across the three builds.
        full.extend_from_slice(name.as_bytes());
        full.push(0);
        full.extend_from_slice(&played.trail.ticks().to_le_bytes());
        for tick in 0..=played.trail.ticks() {
            full.extend_from_slice(&played.trail.at(tick).unwrap().to_le_bytes());
        }
        host += played.stats.allocations;
        ticks += played.trail.ticks();
        count += 1;
    }
    assert_eq!((count, ticks, scenarios.len()), (52, 90558, 32));
    let path = env::var_os("M7_TRAIL").expect("set M7_TRAIL to an unused temporary path");
    std::io::Write::write_all(&mut fs::File::create_new(path).unwrap(), &full).unwrap();
    println!(
        "replays={count} ticks={ticks} scenarios={} script_hosts={num} host_allocs={host} hooks={hooks} vm_allocs={vm} bytes={bytes} collections={collect}",
        scenarios.len()
    );
}
