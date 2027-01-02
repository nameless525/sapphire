//! What `--update` stamps when the tables under a replay change: a replay that's shown to give the same fight, and
//! no other. Two builds with different tables are two setups of one scenario here.

use std::alloc::System;
use std::fs;
use std::path::PathBuf;

use sapphire_core::alloc::CountingAllocator;
use sapphire_ecs::prelude::*;
use sapphire_gameplay::replay::{
    ARCHITECTURE, ChecksumFile, Replay, SCENARIOS, Scenario, ScenarioError, ScenarioSetup, YARD_PUSHED,
    checksums_file_name, duel, find_scenario, prop_yard,
};
use sapphire_gameplay::{ActorId, ActorTransform, CombatSet, ControllerProfile, PropDesc, Simulation};
use sapphire_replay::{Outcome, Record, Suite, check, record};

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

/// Has the opponent stand `X` hundredths of a millimetre to the side as each step from the tenth ends.
fn nudge<const X: i32>(mut runs: Local<'_, u32>, mut actors: Query<'_, '_, &mut ActorTransform>) {
    *runs += 1;
    if *runs >= 10 {
        let opponent = actors.iter_mut().max_by(|a, b| a.position.z.total_cmp(&b.position.z));
        opponent.expect("there are two").position.x += X as f32 / 100_000.0;
    }
}

/// A duel on tables of its own: a profile nobody has is in their hash.
fn duel_on_new_tables<const X: i32>(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    let cast = duel(sim)?;
    sim.add_controller_profile(&ControllerProfile { run_speed: 7.0, ..Default::default() })
        .expect("a good profile");
    if X != 0 {
        sim.add_combat_system(CombatSet::Resolve, nudge::<X>);
    }
    Ok(cast)
}

/// Every step the same.
const SAME: ScenarioSetup = ScenarioSetup::Code(duel_on_new_tables::<0>);
/// Other checksums, and nobody could tell.
const CLOSE: ScenarioSetup = ScenarioSetup::Code(duel_on_new_tables::<10>);
/// The string goes by the opponent.
const OTHER: ScenarioSetup = ScenarioSetup::Code(duel_on_new_tables::<400_000>);

/// The duel on its own tables under other rules: [`nudge`] stands for a change of code, which no hash covers.
fn duel_on_other_rules<const X: i32>(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    let cast = duel(sim)?;
    sim.add_combat_system(CombatSet::Resolve, nudge::<X>);
    Ok(cast)
}

/// The prop yard with one crate more, `X` centimetres to the side of a place nobody comes near, turned by `TURN`
/// degrees on the spot, and on tables of its own if `NEW`. A prop isn't in the tables' hash.
fn yard_with_a_crate<const X: i32, const TURN: i32, const NEW: bool>(
    sim: &mut Simulation,
) -> Result<Vec<ActorId>, ScenarioError> {
    let cast = prop_yard(sim)?;
    let like = sim.props()[YARD_PUSHED];
    let mut place = like.now.position;
    (place.x, place.z) = (-6.0 + X as f32 / 100.0, -4.0);
    let mut another = PropDesc::new(like.shape, place, like.mass);
    let (sin, cos) = ((TURN as f32).to_radians() / 2.0).sin_cos();
    (another.pose.rotation.y, another.pose.rotation.w) = (sin, cos);
    sim.add_prop(&another).expect("there's room");
    if NEW {
        sim.add_controller_profile(&ControllerProfile { run_speed: 7.0, ..Default::default() })
            .expect("a good profile");
    }
    Ok(cast)
}

struct Dir(PathBuf);

impl Dir {
    /// A folder with the replays `names`, each the string on the duel's own tables.
    fn with(test: &str, names: &[&str]) -> Self {
        let dir = Self(std::env::temp_dir().join(format!("sapphire_replay_{test}_{}", std::process::id())));
        let _ = fs::remove_dir_all(&dir.0);
        for name in names {
            record(&Record {
                dir: &dir.replays(),
                out: &dir.out(),
                name,
                scenario: "duel",
                script: "string",
                ticks: Some(300),
                seed: None,
                scenarios: &SCENARIOS,
                architecture: ARCHITECTURE,
            })
            .expect("records");
        }
        dir
    }

    fn replays(&self) -> PathBuf {
        self.0.join("replays")
    }

    fn out(&self) -> PathBuf {
        self.0.join("out")
    }

    fn file(&self, name: &str) -> PathBuf {
        self.replays().join(format!("{name}.sreplay"))
    }

    fn checksums_path(&self) -> PathBuf {
        self.replays().join(checksums_file_name(ARCHITECTURE))
    }

    fn checksums(&self) -> ChecksumFile {
        ChecksumFile::parse(&fs::read_to_string(self.checksums_path()).unwrap()).unwrap()
    }

    fn run(&self, setup: ScenarioSetup, update: bool, only: Option<&str>) -> Outcome {
        self.run_of("duel", setup, update, only)
    }

    fn run_of(&self, scenario: &str, setup: ScenarioSetup, update: bool, only: Option<&str>) -> Outcome {
        let scenario = *find_scenario(&SCENARIOS, scenario).expect("it's there");
        check(&Suite {
            dir: &self.replays(),
            out: &self.out(),
            update,
            only,
            scenarios: &[Scenario { setup, ..scenario }],
            architecture: ARCHITECTURE,
        })
        .expect("it runs")
    }

    fn on_its_own_tables(&self) -> Outcome {
        self.run(find_scenario(&SCENARIOS, "duel").unwrap().setup, false, None)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[track_caller]
fn passes(outcome: &Outcome) {
    assert_eq!((&outcome.failures, &outcome.left), (&vec![], &vec![]));
}

/// The file of a recording from before the setup marker, with the same actions.
fn without_marker(replay: &Replay) -> Vec<u8> {
    let mut recorder =
        sapphire_gameplay::replay::Recorder::new(replay.scenario(), replay.config(), replay.tables_hash())
            .unwrap();
    for actions in replay.actions() {
        recorder.push(&actions).unwrap();
    }
    recorder.finish().encode()
}

#[test]
fn the_same_checksums_are_the_same_fight() {
    let dir = Dir::with("update_same", &["string"]);
    let (file, checksums) = (fs::read(dir.file("string")).unwrap(), fs::read(dir.checksums_path()).unwrap());
    let refused = dir.run(SAME, false, None);
    assert!(refused.failures[0].contains("changed since this replay was recorded"), "{refused:?}");
    // No fight was kept: none is needed.
    passes(&dir.run(SAME, true, None));
    passes(&dir.run(SAME, false, None));
    assert_ne!(fs::read(dir.file("string")).unwrap(), file, "it has the new tables' hash");
    assert_eq!(fs::read(dir.checksums_path()).unwrap(), checksums);
}

#[test]
fn other_checksums_need_the_same_fight() {
    let dir = Dir::with("update_close", &["string"]);
    let before = (fs::read(dir.file("string")).unwrap(), fs::read(dir.checksums_path()).unwrap());
    let now = || (fs::read(dir.file("string")).unwrap(), fs::read(dir.checksums_path()).unwrap());

    // Nobody kept the fight on the old tables.
    let outcome = dir.run(CLOSE, true, None);
    assert!(
        outcome.left[0].starts_with("string: ") && outcome.left[0].contains("no fight of it"),
        "{outcome:?}"
    );
    assert_eq!(now(), before);

    passes(&dir.on_its_own_tables());
    let outcome = dir.run(OTHER, true, None);
    assert_eq!(outcome.failures, Vec::<String>::new());
    let left = &outcome.left[0];
    assert!(left.contains("another fight") && left.contains("first at tick"), "{left}");
    assert_eq!(now(), before);

    // Leaving it, the update kept what the next one asks.
    passes(&dir.run(CLOSE, true, None));
    let after = now();
    assert!(after.0 != before.0 && after.1 != before.1);
    passes(&dir.run(CLOSE, false, None));
    let replay = Replay::decode(&after.0).unwrap();
    let mut old = Replay::decode(&before.0).unwrap();
    old.set_tables_hash(replay.tables_hash());
    assert_eq!(old, replay, "only the hash moved");
}

/// The rules changed and the tables didn't: what's new is taken, and said.
#[test]
fn on_the_same_tables_another_fight_is_written_and_named() {
    let dir = Dir::with("update_rules", &["string"]);
    let before = (fs::read(dir.file("string")).unwrap(), fs::read(dir.checksums_path()).unwrap());
    let close = ScenarioSetup::Code(duel_on_other_rules::<10>);
    let other = ScenarioSetup::Code(duel_on_other_rules::<400_000>);
    let put_back = || fs::write(dir.checksums_path(), &before.1).unwrap();

    let outcome = dir.run(other, true, None);
    passes(&outcome);
    assert!(outcome.changed[0].contains("no fight of it from before"), "{outcome:?}");

    put_back();
    passes(&dir.on_its_own_tables());
    let outcome = dir.run(close, true, None);
    passes(&outcome);
    assert_eq!(outcome.changed, Vec::<String>::new());
    assert_ne!(fs::read(dir.checksums_path()).unwrap(), before.1);

    put_back();
    passes(&dir.on_its_own_tables());
    let outcome = dir.run(other, true, None);
    passes(&outcome);
    let changed = &outcome.changed[0];
    assert!(changed.starts_with("string: ") && changed.contains("first at tick"), "{changed}");
    // It's written all the same, and the next run holds to it.
    let outcome = dir.run(other, false, None);
    passes(&outcome);
    assert_eq!(outcome.changed, Vec::<String>::new());
    assert_eq!(fs::read(dir.file("string")).unwrap(), before.0);
}

/// A copy of the suite's own `prop-yard`, in which nothing but one crate ends up elsewhere or turned.
#[test]
fn a_crate_that_lies_elsewhere_is_another_fight() {
    let dir = Dir::with("update_crate", &[]);
    fs::create_dir_all(dir.replays()).unwrap();
    let recorded = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/replays/prop-yard.sreplay");
    fs::copy(recorded, dir.file("prop-yard")).unwrap();
    let run = |setup, update| dir.run_of("prop-yard", ScenarioSetup::Code(setup), update, None);
    passes(&run(yard_with_a_crate::<0, 0, false>, true));
    passes(&run(yard_with_a_crate::<0, 0, false>, false));
    let before = (fs::read(dir.file("prop-yard")).unwrap(), fs::read(dir.checksums_path()).unwrap());

    // On new tables it's refused.
    let outcome = run(yard_with_a_crate::<20, 0, true>, true);
    assert_eq!(outcome.failures, Vec::<String>::new());
    let left = outcome.left.first().expect("it's left");
    assert!(left.contains("another fight") && left.contains("first at tick 60: it was prop "), "{left}");
    assert!(left.contains("at (-6.00, 0.40, -4.00)") && left.contains("at (-5.80, 0.40, -4.00)"), "{left}");
    assert_eq!(fs::read(dir.file("prop-yard")).unwrap(), before.0);
    // So is one that only turned.
    let outcome = run(yard_with_a_crate::<0, 45, true>, true);
    assert_eq!(outcome.failures, Vec::<String>::new());
    let left = outcome.left.first().expect("it's left");
    let on_the_spot = " at (-6.00, 0.40, -4.00), turned by 45 degrees";
    assert!(left.contains("first at tick 60: it was prop ") && left.contains(on_the_spot), "{left}");
    assert_eq!(fs::read(dir.file("prop-yard")).unwrap(), before.0);
    // A centimetre and five degrees are nothing.
    passes(&run(yard_with_a_crate::<1, 5, true>, true));

    // And on the same ones it's named.
    fs::write(dir.file("prop-yard"), &before.0).unwrap();
    fs::write(dir.checksums_path(), &before.1).unwrap();
    passes(&run(yard_with_a_crate::<0, 0, false>, false));
    let outcome = run(yard_with_a_crate::<20, 0, false>, true);
    passes(&outcome);
    let changed = outcome.changed.first().expect("it's named");
    assert!(changed.contains("first at tick 60: it was prop "), "{changed}");
}

/// A run after the change, or on another branch, leaves a fight on its own tables.
#[test]
fn a_kept_fight_from_other_tables_is_refused() {
    let dir = Dir::with("update_tables", &["string"]);
    passes(&dir.on_its_own_tables());
    let kept = dir.out().join("fights/string.txt");
    let good = fs::read_to_string(&kept).unwrap();
    let before = (fs::read(dir.file("string")).unwrap(), fs::read(dir.checksums_path()).unwrap());
    let tables = Replay::decode(&before.0).unwrap().tables_hash();
    let named = format!("on tables {tables:016x}, ");
    assert!(good.contains(&named), "{:?}", good.lines().nth(1));
    fs::write(&kept, good.replace(&named, &format!("on tables {:016x}, ", tables ^ 1))).unwrap();
    let outcome = dir.run(CLOSE, true, None);
    assert!(outcome.left[0].contains("no fight of it"), "{outcome:?}");

    // A real one: the fight after the change, with the recording from before it put back.
    fs::write(&kept, good).unwrap();
    passes(&dir.run(CLOSE, true, None));
    fs::write(dir.file("string"), &before.0).unwrap();
    fs::write(dir.checksums_path(), &before.1).unwrap();
    let outcome = dir.run(CLOSE, true, None);
    assert!(outcome.left[0].contains("no fight of it"), "{outcome:?}");
}

/// The same tables and checksums, and another file under the name.
#[test]
fn a_kept_fight_of_another_file_is_refused() {
    let dir = Dir::with("update_file", &["string"]);
    passes(&dir.on_its_own_tables());
    let path = dir.file("string");
    let marked = Replay::decode(&fs::read(&path).unwrap()).unwrap();
    let other = without_marker(&marked);
    assert_eq!(Replay::decode(&other).unwrap().tables_hash(), marked.tables_hash());
    fs::write(&path, &other).unwrap();
    let outcome = dir.run(CLOSE, true, None);
    assert!(outcome.left[0].contains("no fight of it"), "{outcome:?}");
    assert_eq!(fs::read(&path).unwrap(), other);
}

/// The same tables and file, and other checksums beside it.
#[test]
fn a_kept_fight_that_reached_other_checksums_is_refused() {
    let dir = Dir::with("update_trail", &["string"]);
    passes(&dir.on_its_own_tables());
    let text = fs::read_to_string(dir.checksums_path()).unwrap();
    let start = text.lines().find(|line| line.starts_with("0 ")).expect("tick 0").to_owned();
    let last = if start.ends_with('0') { "1" } else { "0" };
    let spoiled = format!("{}{last}", &start[..start.len() - 1]);
    fs::write(dir.checksums_path(), text.replace(&start, &spoiled)).unwrap();
    let outcome = dir.run(CLOSE, true, None);
    assert!(outcome.left[0].contains("no fight of it"), "{outcome:?}");
}

#[test]
fn the_rest_is_stamped_beside_one_that_is_left() {
    let dir = Dir::with("update_rest", &["close", "gone"]);
    passes(&dir.on_its_own_tables());
    let checksums = dir.checksums();
    // Its kept fight has a hit less, so what it gives now is another.
    let kept = dir.out().join("fights/gone.txt");
    let text = fs::read_to_string(&kept).unwrap();
    let hit = text.lines().find(|line| line.contains(" hits ")).expect("the string lands").to_owned() + "\n";
    fs::write(&kept, text.replacen(&hit, "", 1)).unwrap();
    let gone = fs::read(dir.file("gone")).unwrap();

    let outcome = dir.run(CLOSE, true, None);
    assert_eq!((outcome.failures.len(), outcome.left.len()), (0, 1), "{outcome:?}");
    assert!(outcome.left[0].starts_with("gone: "));
    assert_eq!(fs::read(dir.file("gone")).unwrap(), gone);
    assert_eq!(dir.checksums().get("gone"), checksums.get("gone"));
    assert_ne!(dir.checksums().get("close"), checksums.get("close"));
    passes(&dir.run(CLOSE, false, Some("close")));
    assert_eq!(dir.run(CLOSE, false, Some("gone")).failures.len(), 1);
}

/// A recording from before the setup marker says nothing of how it was set up, and the checksums it reaches do.
#[test]
fn one_without_a_setup_marker_goes_by_the_same_rule() {
    let dir = Dir::with("update_legacy", &["string"]);
    let marked = Replay::decode(&fs::read(dir.file("string")).unwrap()).unwrap();
    fs::write(dir.file("string"), without_marker(&marked)).unwrap();
    let own = find_scenario(&SCENARIOS, "duel").unwrap().setup;
    // Its checksums on the older rules of timing.
    passes(&dir.run(own, true, None));
    passes(&dir.run(CLOSE, true, None));
    let stamped = Replay::decode(&fs::read(dir.file("string")).unwrap()).unwrap();
    assert!(!stamped.recorded_plain() && !stamped.exact_timing(), "it keeps the rules it was recorded on");
    assert_ne!(stamped.tables_hash(), marked.tables_hash());
}
