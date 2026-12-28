//! Between-step incidence at M6 replay boundaries. No native Jolt state or write counts.
//! In a clean M6 checkout with cached crates and Rust 1.99.0 installed, set PROBE
//! to this file's absolute path. Use a fresh target outside the checkout.
//!
//!     set -eu
//!     test "$(git --no-replace-objects rev-parse HEAD)" = a73ae4fcc6ec799488fe037bdacd6dceb476742e
//!     status_text="$(git --no-optional-locks status --porcelain)"
//!     test -z "$status_text"
//!     python3 -ISB "${PROBE%.rs}.py" --inputs tests/replays
//!     CARGO_TARGET_DIR="$(mktemp -d /private/tmp/m7-poses.XXXXXXXX)"
//!     export CARGO_TARGET_DIR
//!     cargo +1.99.0 build --frozen --lib -p sapphire_replay -p sapphire_gameplay -p sapphire_core
//!     d="$CARGO_TARGET_DIR/debug"
//!     rustc +1.99.0 --edition 2024 -L dependency="$d/deps" \
//!       --extern sapphire_replay="$d/libsapphire_replay.rlib" \
//!       --extern sapphire_gameplay="$d/libsapphire_gameplay.rlib" \
//!       --extern sapphire_core="$d/libsapphire_core.rlib" "$PROBE" -o "$d/poses"
//!     "$d/poses" tests/replays "$d/capture"
//!     python3 -ISB "${PROBE%.rs}.py" --compare "$d/capture"
//!
//! Observation allocates outside the counted steps. Do not infer timing from it.
#[cfg(not(all(target_arch = "aarch64", target_os = "macos")))]
compile_error!("The reference is for aarch64-apple-darwin");

use sapphire_core::alloc::{CountingAllocator, is_installed};
use sapphire_gameplay::{actor_body, replay::*};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{BufWriter, Write},
    path::PathBuf,
};

#[global_allocator]
static GLOBAL: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);

// The four slots only decide whether to scan the whole eligible set.
fn guarded(rows: &[usize], equal: u128) -> u128 {
    let n = rows.len();
    if n == 0
        || [0, n / 3, 2 * n / 3, n - 1]
            .iter()
            .all(|&i| equal & (1 << rows[i]) == 0)
    {
        return 0;
    }
    rows.iter().fold(0, |mask, &i| mask | (1 << i)) & equal
}

fn main() {
    assert!(is_installed());
    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let dir = args.next().expect("tests/replays directory");
    let out = args.next().expect("new capture directory");
    assert!(args.next().is_none());
    let checks = ChecksumFile::parse(
        &fs::read_to_string(dir.join(checksums_file_name(env::consts::ARCH))).unwrap(),
    )
    .unwrap();
    assert_eq!(checks.architecture(), env::consts::ARCH);
    let files: BTreeSet<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "sreplay"))
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(files, checks.names().map(str::to_owned).collect());
    assert_eq!(files.len(), 52);

    fs::create_dir(&out).unwrap();
    let writer = |path| BufWriter::new(fs::File::create_new(out.join(path)).unwrap());
    let mut trace = writer("pose_ticks.csv");
    let mut summary = writer("poses.csv");
    writeln!(trace, "name,tick,rows,live,off_field,no_controller,nonlive_checks,gate,equal_bits,defeated_bits,zero_delta_bits").unwrap();
    writeln!(summary, "name,ticks,max_actors,rows,unchanged,guarded_skips,stable_roster_ticks,all_equal_ticks,live,off_field,no_controller,nonlive_checks,comparable,defeated,defeated_skips,nondefeated_reselected,zero_delta,nondefeated_zero,nondefeated_zero_reselected,cold_rows,command_rows,changed_roster_rows").unwrap();
    let mut ticks = 0;
    for name in checks.names() {
        let expected = checks.get(name).unwrap();
        let replay =
            Replay::decode(&fs::read(dir.join(format!("{name}.sreplay"))).unwrap()).unwrap();
        assert_eq!(replay.ticks(), expected.ticks());
        let mut player = Player::new(replay, &sapphire_replay::SCENARIOS).unwrap();
        let mut prev: Vec<(_, _)> = Vec::new();
        let mut seen: BTreeSet<_> = player.simulation().actors().map(|a| a.id).collect();
        let mut peak = 0;
        let (mut rows, mut unchanged, mut skips, mut stable, mut equal) = (0, 0, 0, 0, 0);
        let (mut live, mut off, mut missing, mut absent) = (0, 0, 0, 0);
        let (mut comparable, mut defeated, mut defeated_skips, mut reselected) = (0, 0, 0, 0);
        let (mut zero, mut active_zero, mut selected_zero) = (0, 0, 0);
        let (mut cold, mut commands, mut changed) = (0, 0, 0);

        while player.step() {
            let t = player.trail().ticks();
            let sim = player.simulation();
            let world = sim.physics();
            let assert_absent = |id| {
                assert!(world.body_pose(id).is_none());
                assert!(world.body_shape(id).is_none());
                assert!(world.body_groups(id).is_none());
            };
            let mut present = Vec::new();
            let (mut bench, mut unbound, mut gone) = (0, 0, 0);
            let (mut fallen, mut frozen) = (0u128, 0u128);
            let mut last = 0;
            for a in sim.actors() {
                assert!(a.id.raw() > last);
                last = a.id.raw();
                seen.insert(a.id);
                let id = actor_body(a.id);
                if a.off_field || !a.controller.is_active() {
                    if a.off_field {
                        bench += 1;
                    } else {
                        unbound += 1;
                    }
                    assert_absent(id);
                    continue;
                }
                let body = world
                    .body_pose(id)
                    .expect("on-field controller lacks capsule");
                let dead = a.fighter.is_defeated();
                assert!(present.len() < 128);
                fallen |= u128::from(dead) << present.len();
                frozen |= u128::from(a.clock_delta.as_subticks() == 0) << present.len();
                present.push((
                    (
                        a.id,
                        a.teleports,
                        a.controller.profile().unwrap(),
                        dead,
                        world.body_shape(id).unwrap(),
                        world.body_groups(id).unwrap(),
                    ),
                    (
                        body.position.to_array().map(f32::to_bits),
                        body.rotation.to_array().map(f32::to_bits),
                    ),
                ));
            }
            // Repeated checks of previously observed IDs. Not a count of despawns.
            for &id in &seen {
                if sim.actor(id).is_none() {
                    gone += 1;
                    assert_absent(actor_body(id));
                }
            }
            let n = present.len();
            let count = sim.actors().len();
            assert_eq!(count, n + bench + unbound);
            assert_eq!(seen.len(), count + gone);
            assert!(n > 0, "empty capsule batch outside pinned corpus");
            live += count;
            off += bench;
            missing += unbound;
            absent += gone;
            rows += n;
            peak = peak.max(n);
            defeated += fallen.count_ones();
            zero += frozen.count_ones();
            active_zero += (frozen & !fallen).count_ones();

            // Player::step can apply commands on either boundary, including a deferred entry.
            let command = player
                .replay()
                .commands()
                .iter()
                .any(|(at, _)| *at == t || *at == t - 1);
            let mut matches = 0u128;
            let gate = if t == 1 {
                cold += n;
                "cold"
            } else if command {
                commands += n;
                "command"
            } else if n != prev.len() || present.iter().zip(&prev).any(|(a, b)| a.0 != b.0) {
                changed += n;
                "roster"
            } else {
                stable += 1;
                comparable += n;
                for i in 0..n {
                    matches |= u128::from(present[i].1 == prev[i].1) << i;
                }
                unchanged += matches.count_ones();
                equal += usize::from(matches.count_ones() as usize == n);
                let all = guarded(&(0..n).collect::<Vec<_>>(), matches);
                skips += all.count_ones();
                defeated_skips += (all & fallen).count_ones();
                // Keep the full roster gate, then resample after removing defeated actors.
                let active: Vec<_> = (0..n).filter(|&i| fallen & (1 << i) == 0).collect();
                let selected = guarded(&active, matches);
                reselected += selected.count_ones();
                selected_zero += (selected & frozen).count_ones();
                "compare"
            };
            writeln!(trace, "{name},{t},{n},{count},{bench},{unbound},{gone},{gate},{matches:x},{fallen:x},{frozen:x}").unwrap();
            prev = present;
        }
        let played = player.finish();
        played.allocation_gate().unwrap();
        // first_difference alone tests only a shared prefix.
        assert_eq!(played.trail.ticks(), expected.ticks());
        assert_eq!(expected.first_difference(&played.trail), None);
        assert_eq!(live, rows + off + missing);
        assert_eq!(rows, comparable + cold + commands + changed);
        ticks += played.trail.ticks();
        writeln!(summary, "{name},{},{peak},{rows},{unchanged},{skips},{stable},{equal},{live},{off},{missing},{absent},{comparable},{defeated},{defeated_skips},{reselected},{zero},{active_zero},{selected_zero},{cold},{commands},{changed}", played.trail.ticks()).unwrap();
    }
    assert_eq!(ticks, 90558);
    trace.flush().unwrap();
    summary.flush().unwrap();
}
