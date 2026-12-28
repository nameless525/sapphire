//! Rebuild the same fixed schedules with Bevy's deterministic system shuffler.
//! Only the replay tool's tests enable this feature.

use bevy_ecs::schedule::ScheduleLabel;
use sapphire_ecs::prelude::*;

use super::{Path, Player, Replay, SCENARIOS, fs, replay_path};

const SEEDS: [u64; 4] = [1, 2, 7, 16];

fn shuffle(schedules: &mut Schedules, seed: u64) {
    // The world has already run startup. Changing settings alone won't trigger a
    // rebuild, so register an empty set. It adds neither systems nor ordering edges.
    #[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
    struct Rebuild;

    for label in [FixedFirst.intern(), FixedCombat.intern(), FixedPhysics.intern(), FixedPost.intern()] {
        let schedule = schedules.get_mut(label).unwrap();
        let mut settings = schedule.get_build_settings();
        settings.shuffle_seed = Some(seed);
        schedule.set_build_settings(settings).configure_sets(Rebuild);
        assert!(schedule.is_changed(), "{label:?} schedule seed {seed}");
    }
}

#[test]
fn varies_unordered_systems_only() {
    #[derive(Resource, Default)]
    struct Log(Vec<&'static str>);

    let log = |entry: &'static str| move |mut log: ResMut<'_, Log>| log.0.push(entry);
    let mut orders = std::collections::BTreeSet::new();
    for seed in SEEDS {
        let mut ecs = Ecs::new();
        ecs.world_mut().insert_resource(Log::default());
        let input = move |clock: Res<'_, WorldClock>, mut log: ResMut<'_, Log>| {
            assert_eq!(clock.0.ticks(), 0, "schedule seed {seed}");
            log.0.push("input");
        };
        let clocks = move |clock: Res<'_, WorldClock>, mut log: ResMut<'_, Log>| {
            assert_eq!(clock.0.ticks(), 1, "schedule seed {seed}");
            log.0.push("clocks");
        };
        ecs.add_systems(FixedFirst, input.in_set(SimSet::Input))
            .add_systems(FixedFirst, clocks.after(SimSet::Clocks))
            .add_systems(FixedCombat, (log("a"), log("b"), log("c"), log("d")))
            .add_systems(FixedPost, log("post"));
        ecs.startup();
        shuffle(&mut ecs.world_mut().resource_mut::<Schedules>(), seed);
        ecs.fixed_step();
        let log = &ecs.world().resource::<Log>().0;
        assert_eq!(log[..2], ["input", "clocks"], "schedule seed {seed}");
        assert_eq!(log[6], "post", "schedule seed {seed}");
        orders.insert(log[2..6].to_vec());
    }
    assert!(orders.len() > 1, "seeds {SEEDS:?} gave only {orders:?}");
}

/// Every tick must agree on this architecture with the same inputs and simulation RNG seeds.
#[test]
fn preserves_recorded_combat_and_traversal() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays");
    for name in ["arena-energy", "arena-scripted", "course-mantle"] {
        let bytes = fs::read(replay_path(&dir, name)).unwrap();
        let play = |seed| {
            let mut player = Player::new(Replay::decode(&bytes).unwrap(), &SCENARIOS).unwrap();
            if let Some(seed) = seed {
                shuffle(&mut player.simulation_mut().resource_mut::<Schedules>(), seed);
            }
            player.run_to_end();
            player.check_commands().unwrap();
            player.finish().trail
        };
        let normal = play(None);
        for seed in SEEDS {
            eprintln!("playing {name} with schedule seed {seed}");
            let shuffled = play(Some(seed));
            assert_eq!(shuffled.ticks(), normal.ticks(), "{name} schedule seed {seed}");
            for tick in 0..=normal.ticks() {
                assert_eq!(shuffled.at(tick), normal.at(tick), "{name} schedule seed {seed}, tick {tick}");
            }
        }
    }
}
