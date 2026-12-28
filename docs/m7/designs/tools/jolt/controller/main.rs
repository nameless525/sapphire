// Native lockstep differential against two independent M6 simulation instances.
use sapphire_core::alloc::{CountingAllocator, is_installed};
use sapphire_gameplay::replay::{ChecksumFile, Player, Replay};
use sapphire_physics::probe;
use std::{fs, path::Path};
mod fixtures;

#[global_allocator]
static GLOBAL: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);

fn replays() {
    let dir = Path::new("tests/replays");
    let checks =
        ChecksumFile::parse(&fs::read_to_string(dir.join("checksums.aarch64.txt")).unwrap())
            .unwrap();
    assert_eq!(checks.architecture(), "aarch64");
    assert_eq!(checks.names().count(), 52);
    println!(
        "name,ticks,sweeps,multi,body_wins,casts,hits,reused,reused_hits,contacts,positive,moves,unresolved,cast_ticks,reuse_ticks"
    );
    let mut total = 0;
    for name in checks.names() {
        let bytes = fs::read(dir.join(format!("{name}.sreplay"))).unwrap();
        let make =
            || Player::new(Replay::decode(&bytes).unwrap(), &sapphire_replay::SCENARIOS).unwrap();
        probe::reset();
        probe::begin(false);
        let mut original = make();
        probe::begin(true);
        let mut candidate = make();
        probe::finish();
        assert_eq!(original.trail(), candidate.trail(), "{name} setup");
        probe::cold(); // Exclude initialization, including any reuse it could prime.
        let mut ticks = 0;
        let mut cast_ticks = 0;
        let mut reuse_ticks = 0;
        loop {
            let before = probe::counts();
            probe::begin(false);
            let advanced = original.step();
            probe::begin(true);
            assert_eq!(candidate.step(), advanced);
            probe::finish();
            if !advanced {
                break;
            }
            ticks += 1;
            let after = probe::counts();
            // Preserve the two sparse penetration cases separately. The
            // first move runs out of pushes, the later one resolves.
            let expected = match (name, ticks) {
                ("party-three-kinds", 502) => (4, 1),
                ("party-three-kinds", 871) => (1, 0),
                _ => (0, 0),
            };
            assert_eq!(
                (
                    after.positive - before.positive,
                    after.unresolved - before.unresolved
                ),
                expected,
                "{name} tick {ticks} positive and unresolved counts"
            );
            cast_ticks += u32::from(after.casts > before.casts);
            reuse_ticks += u32::from(after.reused > before.reused);
            assert_eq!(
                original.trail().end(),
                candidate.trail().end(),
                "{name} tick {ticks}"
            );
        }
        for player in [original, candidate] {
            let played = player.finish();
            played.allocation_gate().unwrap();
            let recorded = checks.get(name).unwrap();
            assert_eq!(
                recorded.ticks(),
                played.trail.ticks(),
                "{name} trail length"
            );
            assert!(recorded.first_difference(&played.trail).is_none(), "{name}");
        }
        let probe::Counts {
            sweeps,
            multi,
            body_wins,
            casts,
            hits,
            reused,
            reused_hits,
            contacts,
            positive,
            moves,
            unresolved,
        } = probe::counts();
        println!(
            "{name},{ticks},{sweeps},{multi},{body_wins},{casts},{hits},{reused},{reused_hits},{contacts},{positive},{moves},{unresolved},{cast_ticks},{reuse_ticks}"
        );
        total += ticks;
    }
    assert_eq!(total, 90558);
}

fn main() {
    assert!(cfg!(target_arch = "aarch64") && is_installed());
    assert_eq!(probe::CACHE_BYTES, 8192);
    eprintln!("cache_bytes={}", probe::CACHE_BYTES);
    fixtures::check();
    replays();
}
