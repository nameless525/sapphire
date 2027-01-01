//! What steps with bodies cost, beside the lines M7's plan has for them (D1 and D2), and what they worked on.
//!
//! ```text
//! cargo run --release -p sapphire_gameplay --example bodies_bench [rounds] [ticks]
//! ```
//!
//! Four scenes, in alternating rounds:
//!
//! - **pile:** as many rigid bodies as a world takes, in a pit, stirred so that every step begins with all of them
//!   awake.
//! - **six:** six people of 18 parts in a heap in one solver, who hold on to each other and to sixty times the mass
//!   of a hand, are pulled toward a pose and get a blow each second: what D2's stop lines are held to, for two steps
//!   of 1/120 s a tick.
//! - **prop-yard**, **coopers-yard:** the recordings of those names.
//!
//! It prints two tables. **The counts** are the same on every machine and in every build: the tests at the end of
//! this file hold them, and CI runs those. **The times** say what this machine took, and nothing here judges them. A
//! row is one part of a tick, over the steps of every round, with the least and the most of the rounds' own 95th
//! percentiles, since one busy round raises the rest. A yard's step is the whole simulation's, its characters and
//! hits with its props, so it's more than its line is for. A world's checksum goes over the physics world alone, and
//! a run's over the whole simulation. A yard's are taken right after the recording's own, so what they read is in the
//! cache.
//!
//! `ticks` is how long the pile and the six go on in a round. 36,000 is ten minutes of each, for a soak: a step that
//! drops a contact or allocates, a body of the pile that sleeps or leaves the pit, or people who no longer touch end
//! the run. Stirring packs the pile closer all the while, so a longer run works on a denser pile, with a third more
//! contacts in ten minutes: compare two runs only if they had the same `ticks`.

#![allow(clippy::print_stdout, reason = "a bench's output is what it's for")]

#[path = "../../sapphire_physics/tests/common/held.rs"]
mod held;
#[path = "../../sapphire_physics/tests/common/people.rs"]
mod people;
#[path = "../../sapphire_physics/tests/common/pile.rs"]
mod pile;
#[path = "../../sapphire_physics/examples/support/rounds.rs"]
mod rounds;

use std::alloc::System;
use std::fmt::Write as _;
use std::time::Duration;

use rounds::Rounds;
use sapphire_core::alloc::{self, CountingAllocator};
use sapphire_gameplay::StateHasher;
use sapphire_gameplay::replay::{Player, Replay, SCENARIOS};
use sapphire_physics::dynamics::{Met, solver_allocations};
use sapphire_physics::{PhysicsWorld, SolverCounts};
use sapphire_time::Stopwatch;

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

const PROP_YARD: &[u8] = include_bytes!("../../../tests/replays/prop-yard.sreplay");
const COOPERS_YARD: &[u8] = include_bytes!("../../../tests/replays/coopers-yard.sreplay");

const ROUNDS: usize = 7;
/// Ten seconds.
const TICKS: u32 = 600;
/// How long the pile falls before it's counted and timed. It has landed after some 480 ticks: its mean height then
/// holds to 2 mm for four seconds, and about 50 bodies a tick move by over 1 mm, as in all the time after.
const FALL: u32 = 600;

/// µs on Desktop-High, Desktop-Low, Mobile-High and Mobile-Low: `docs/m7/designs/m7-acceptance.md#bodies-bench`.
const FIXED_ZONE: &str = "340/340/380/550";
/// As D2's row there has them, which names none for a phone. They're for people of 19 parts, and these have 18.
const GROUP: &str = "240/170/-/- (cap 180/130/-/-), written for 19 parts each";

/// What came of something that each step has some of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tally {
    least: u32,
    most: u32,
    sum: u64,
}

impl Default for Tally {
    fn default() -> Self {
        Self { least: u32::MAX, most: 0, sum: 0 }
    }
}

impl Tally {
    fn add(&mut self, count: u32) {
        self.least = self.least.min(count);
        self.most = self.most.max(count);
        self.sum += u64::from(count);
    }
}

/// What a round worked on, and what it asked of the heap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    steps: u64,
    bodies: Tally,
    awake: Tally,
    pairs: Tally,
    contacts: Tally,
    /// Bytes of the physics world that a checksum reads.
    hashed: Option<Tally>,
    /// By Rust and by Jolt, in the steps and the checksums.
    allocations: [u64; 2],
}

impl Counts {
    fn add(&mut self, bodies: u32, awake: u32, SolverCounts { pairs, contacts, .. }: SolverCounts) {
        self.steps += 1;
        self.bodies.add(bodies);
        self.awake.add(awake);
        self.pairs.add(pairs);
        self.contacts.add(contacts);
    }

    /// Runs `part`, and adds what it took from the heap.
    fn timed<R>(&mut self, part: impl FnOnce() -> R) -> (R, Duration) {
        let solver = solver_allocations();
        let stopwatch = Stopwatch::start();
        let (result, rust) = alloc::count_in_scope(part);
        let time = stopwatch.elapsed();
        self.allocations[0] += rust.allocations;
        self.allocations[1] += solver_allocations() - solver;
        (result, time)
    }

    /// The physics world's share of a checksum: what the simulation's reads of it, by the same hasher.
    fn checksum(&mut self, world: &PhysicsWorld) -> Duration {
        let mut bytes = 0;
        let (_, time) = self.timed(|| {
            let mut hasher = StateHasher::new();
            world.write_canonical(&mut |chunk| {
                bytes += chunk.len() as u32;
                hasher.bytes(chunk);
            });
            std::hint::black_box(hasher.finish())
        });
        self.hashed.get_or_insert_default().add(bytes);
        time
    }
}

/// One part of a tick: what it's called, the line it's held to if the plan has one, and its time in each.
struct Part {
    name: &'static str,
    line: &'static str,
    times: Vec<Duration>,
}

impl Part {
    fn new(name: &'static str, line: &'static str, ticks: u32) -> Self {
        Self { name, line, times: Vec::with_capacity(ticks as usize) }
    }
}

struct Round {
    counts: Counts,
    parts: Vec<Part>,
}

fn pile(ticks: u32) -> Round {
    let mut pile = pile::Pile::new();
    let mut counts = Counts::default();
    let [mut step, mut checksum] = [("step", FIXED_ZONE), ("the world's checksum", "-")]
        .map(|(name, line)| Part::new(name, line, ticks));
    for tick in 0..FALL + ticks {
        pile.stir();
        let awake = pile.world.take_stats().rigid_awake;
        let ((), time) = counts.timed(|| pile.step());
        let stats = pile.world.take_stats();
        assert_eq!(stats.rigid_steps_overflowed, 0, "in tick {tick}");
        assert!(pile.is_whole(), "a body left the pit in tick {tick}");
        if tick < FALL {
            continue;
        }
        step.times.push(time);
        checksum.times.push(counts.checksum(&pile.world));
        assert_eq!(awake, stats.rigid_bodies, "a body of the pile sleeps through tick {tick}");
        counts.add(stats.rigid_bodies, awake, pile.world.solver_counts());
    }
    Round { counts, parts: vec![step, checksum] }
}

fn six(ticks: u32) -> Round {
    let mut group = held::stress();
    let mut counts = Counts::default();
    let [mut step, mut solver] = [("two steps, 18 parts each", GROUP), ("of them, the solver", "-")]
        .map(|(name, line)| Part::new(name, line, ticks));
    for tick in 0..ticks {
        if tick % 60 == 0 {
            held::blow(&mut group, tick as usize / 60);
        }
        let (mut both, mut solved) = (Duration::ZERO, Duration::ZERO);
        for _ in 0..2 {
            let ((), drive) = counts.timed(|| group.drive());
            let (_, solve) = counts.timed(|| group.solve(held::DOWN));
            both += drive + solve;
            solved += solve;
            let solver_counts = group.figure.solver_counts();
            let bodies = group.crowd.parts.iter().flatten().count() as u32;
            counts.add(bodies, solver_counts.awake, solver_counts);
            let pushes = group.pushes.iter();
            let others = pushes.filter(|push| match push.met {
                Met::Part(other) => other / people::PERSON != push.part / people::PERSON,
                Met::Ground => false,
            });
            assert!(others.count() >= held::SEATS, "people who hardly touch in tick {tick}");
        }
        step.times.push(both);
        solver.times.push(solved);
    }
    Round { counts, parts: vec![step, solver] }
}

fn yard(recording: &[u8]) -> Round {
    let replay = Replay::decode(recording).expect("a recording of this repository's");
    let ticks = replay.ticks();
    let mut player = Player::new(replay, &SCENARIOS).expect("it was recorded on these tables");
    let mut counts = Counts::default();
    let [mut step, mut checksum, mut share] =
        [("the whole step", FIXED_ZONE), ("the run's checksum", "-"), ("of it, the world's", "-")]
            .map(|(name, line)| Part::new(name, line, ticks));
    loop {
        // Going from one zone to another is no part of a step.
        player.enter_due_zone().expect("the recording did");
        let solver = solver_allocations();
        if !player.step() {
            break;
        }
        counts.allocations[1] += solver_allocations() - solver;
        let sim = player.simulation();
        let stats = sim.stats();
        step.times.push(stats.last_step);
        let (_, time) = counts.timed(|| std::hint::black_box(sim.checksum()));
        checksum.times.push(time);
        share.times.push(counts.checksum(sim.physics()));
        counts.add(stats.physics.rigid_bodies, stats.props_awake, sim.physics().solver_counts());
    }
    player.check_commands().expect("the recording's commands ran");
    let stats = player.simulation().stats();
    assert_eq!((counts.steps, stats.prop_steps_overflowed), (u64::from(ticks), 0));
    counts.allocations[0] += stats.allocations;
    Round { counts, parts: vec![step, checksum, share] }
}

/// A scene's name, and a round of it for so many ticks.
type Scene = (&'static str, fn(u32) -> Round);

/// A yard's recording says itself how long it is.
const SCENES: [Scene; 4] = [
    ("pile", pile),
    ("six", six),
    ("prop-yard", |_| yard(PROP_YARD)),
    ("coopers-yard", |_| yard(COOPERS_YARD)),
];

fn counts_table(rows: &[(&str, Counts)]) -> String {
    let mut table = String::from(
        "scene        | steps | bodies    | awake     | pairs, all |  most | contacts, all |  most | hashed, B     | allocated\n",
    );
    for (scene, counts) in rows {
        let Counts { steps, bodies, awake, pairs, contacts, hashed, allocations: [rust, jolt] } = counts;
        let between = |tally: &Tally| format!("{}-{}", tally.least, tally.most);
        let hashed = hashed.as_ref().map_or_else(|| "-".to_owned(), between);
        writeln!(
            table,
            "{scene:12} | {steps:5} | {:9} | {:9} | {:10} | {:5} | {:13} | {:5} | {hashed:13} | {rust}+{jolt}",
            between(bodies),
            between(awake),
            pairs.sum,
            pairs.most,
            contacts.sum,
            contacts.most,
        )
        .expect("a string takes it");
    }
    table
}

/// A part's rounds, read at both percentiles.
struct Row {
    scene: &'static str,
    name: &'static str,
    line: &'static str,
    p95: Rounds,
    p99: Rounds,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    assert!(alloc::is_installed(), "the count of allocations would read 0 whatever a step did");
    let mut numbers = std::env::args().skip(1).map(|number| number.parse::<u32>());
    let rounds = numbers.next().transpose()?.map_or(ROUNDS, |rounds| rounds as usize);
    let ticks = numbers.next().transpose()?.unwrap_or(TICKS);
    if rounds == 0 || ticks == 0 {
        return Err("rounds and ticks must be positive".into());
    }

    let mut counted: Vec<(&str, Counts)> = Vec::new();
    let mut rows: Vec<Row> = Vec::new();
    for number in 0..rounds {
        for (scene, play) in SCENES {
            let Round { counts, parts } = play(ticks);
            assert_eq!(counts.allocations, [0; 2], "{scene} allocates, by Rust and by Jolt");
            match counted.iter().find(|(name, _)| *name == scene) {
                None => counted.push((scene, counts)),
                Some((_, first)) => assert_eq!(*first, counts, "{scene} counts otherwise in round {number}"),
            }
            for Part { name, line, times } in parts {
                let at = rows.iter().position(|row| (row.scene, row.name) == (scene, name));
                let at = at.unwrap_or_else(|| {
                    let (p95, p99) = (Rounds::new("p95", 950), Rounds::new("p99", 990));
                    rows.push(Row { scene, name, line, p95, p99 });
                    rows.len() - 1
                });
                rows[at].p95.add(times.clone());
                rows[at].p99.add(times);
            }
        }
    }

    println!("counts of one round, the same in every round\n{}", counts_table(&counted));
    println!("times of {rounds} alternating rounds on {}, in µs", std::env::consts::ARCH);
    println!(
        "scene        | part                      | ticks  | median  | p95     | p99     | most     | p95 by round       | line, DH/DL/MH/ML"
    );
    let micros = |time: Duration| time.as_secs_f64() * 1e6;
    for Row { scene, name, line, mut p95, mut p99 } in rows {
        let (by_95, by_99) = (p95.summary(), p99.summary());
        let spread = format!("{:.2} to {:.2}", micros(by_95.highs.0), micros(by_95.highs.1));
        println!(
            "{scene:12} | {name:25} | {:6} | {:7.2} | {:7.2} | {:7.2} | {:8.2} | {spread:18} | {line}",
            by_95.steps,
            micros(by_95.all.median),
            micros(by_95.all.high),
            micros(by_99.all.high),
            micros(by_95.all.worst),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPECTED: &str = "\
scene        | steps | bodies    | awake     | pairs, all |  most | contacts, all |  most | hashed, B     | allocated
pile         |   600 | 256-256   | 256-256   |     677764 |  1160 |        392893 |   678 | 28944-28944   | 0+0
six          |  1200 | 109-109   | 109-109   |     476664 |   503 |        235108 |   244 | -             | 0+0
prop-yard    |   840 | 1-14      | 1-14      |       4351 |    19 |          4086 |    18 | 236-1732      | 0+0
coopers-yard |   540 | 9-9       | 0-9       |       1853 |    10 |          1740 |    10 | 1156-1156     | 0+0
";

    /// What each scene works on is the same on every machine, and no step of any asks for memory. One that changes
    /// says that what the bench times has changed, so its times can't be compared with older ones.
    ///
    /// One test, since Jolt's count of allocations is the process's.
    #[test]
    fn the_scenes_work_on_what_they_did() {
        assert!(alloc::is_installed());
        let counted = SCENES.map(|(scene, play)| (scene, play(TICKS).counts));
        let table = counts_table(&counted);
        assert_eq!(table, EXPECTED, "\n{table}");
    }
}
