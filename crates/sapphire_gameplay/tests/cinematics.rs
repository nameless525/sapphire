//! A move's cinematic (M3 Q3b) through the public API: the move names it, the fight loads it by that name
//! and refuses a set naming one it hasn't, and the run starts on the move's first tick, holding the others
//! while the move plays through at its own speed.

mod support;

use sapphire_core::Name;
use sapphire_gameplay::replay::{PlayError, Recording, SCENARIOS, find_scenario, find_script};
use sapphire_gameplay::{
    ActorId, ActorSpawn, Buttons, CinematicError, Place, SimConfig, Simulation, TickActions, TimelineProgress,
};
use sapphire_math::Vec3;
use sapphire_moves::{EnergyDocument, MoveSet, MoveSetDocument};
use sapphire_time::SUBTICKS_PER_TICK;
use sapphire_timeline::{TimelineDocument, TimelineSimulation};
use support::{SLICE, press};

const CINEMATIC_DOCUMENT: &str = include_str!("../../sapphire_timeline/test_content/cinematic.timeline.ron");
/// How long `CINEMATIC_DOCUMENT` runs, in steps.
const CINEMATIC_TICKS: u32 = 150;
/// How long the player's ultimate's cinematic runs, in steps: 2.4 s.
const ULTIMATE_TICKS: u32 = 144;
/// What the test content's `spin` names, in the tests below.
const FINISHER: &str = "finisher";

fn cinematic() -> TimelineSimulation {
    TimelineDocument::from_ron(CINEMATIC_DOCUMENT).expect("reads").cook().expect("cooks").simulation
}

/// The test content, with its `spin` (on the ultimate button) naming `cinematic`.
fn slice_naming(cinematic: &str) -> MoveSet {
    let mut document = MoveSetDocument::parse(SLICE).expect("parses");
    let spin = document.moves.iter_mut().find(|mv| mv.name == "spin").expect("the test content spins");
    spin.cinematic = Some(cinematic.to_owned());
    document.compile().expect("compiles")
}

/// Two actors on the set naming the finisher, twenty metres apart, out of the spin's reach, with it loaded if `loaded`.
fn fight(loaded: bool) -> (Simulation, ActorId, ActorId) {
    fight_on(slice_naming(FINISHER), loaded)
}

fn fight_on(set: MoveSet, loaded: bool) -> (Simulation, ActorId, ActorId) {
    let mut sim = Simulation::new(SimConfig::default());
    if loaded {
        sim.add_cinematic(FINISHER, cinematic()).expect("loads");
    }
    let moves = sim.add_move_set(set);
    let owner = sim.spawn(ActorSpawn { moves: Some(moves), ..ActorSpawn::default() }).expect("room");
    let other = sim
        .spawn(ActorSpawn {
            moves: Some(moves),
            position: Vec3::new(0.0, 0.0, 20.0),
            ..ActorSpawn::default()
        })
        .expect("room");
    (sim, owner, other)
}

fn current(sim: &Simulation, actor: ActorId) -> Option<Name> {
    sim.actor(actor).expect("alive").moves.current.map(|mv| mv.name)
}

fn delta(sim: &Simulation, actor: ActorId) -> u64 {
    sim.actor(actor).expect("alive").clock_delta.as_subticks()
}

#[test]
fn a_move_starts_its_cinematic_on_its_first_tick_and_it_plays_to_its_end() {
    let (mut sim, owner, _) = fight(true);
    sim.check_cinematics().expect("it's loaded");
    sim.step(&press(owner, Buttons::ULTIMATE));
    assert_eq!(current(&sim, owner), Some(Name::intern("spin")));
    let id = sim.timeline().expect("playing").id;
    assert_eq!(
        sim.timeline(),
        Some(TimelineProgress { id, tick: 0, ticks: CINEMATIC_TICKS, owner: Some(owner) })
    );
    assert_eq!(sim.timelines_played(), 1);
    assert_eq!(sim.timeline_steps_held(), CINEMATIC_TICKS, "it holds input from the move's first tick");

    for _ in 1..CINEMATIC_TICKS {
        sim.step(&press(owner, Buttons::ULTIMATE));
    }
    assert!(sim.timeline().is_some(), "still on its last step");
    sim.step(&TickActions::NEUTRAL);
    assert_eq!(sim.timeline(), None);
    assert_eq!(sim.timelines_played(), 1, "pressing all through it started nothing more");
    assert_eq!(sim.cinematics_refused(), 0);
}

/// Its time scale slows the world and counter-scales the owner's clock, as a perfect dodge does, so the
/// owner's move plays through at its own speed while the other is held; and both come back at its end.
#[test]
fn the_others_are_held_while_the_owners_move_plays_through() {
    let (mut sim, owner, other) = fight(true);
    sim.step(&press(owner, Buttons::ULTIMATE));
    let tick = u64::from(SUBTICKS_PER_TICK);
    let mut slowed = None;
    for step in 1..CINEMATIC_TICKS {
        sim.step(&TickActions::NEUTRAL);
        if delta(&sim, other) < tick {
            slowed = Some(step);
            break;
        }
    }
    let slowed = slowed.expect("the cinematic slows the world");
    assert!((45..=47).contains(&slowed), "slowed on step {slowed}");
    assert_eq!(delta(&sim, other), 300, "the other is held at 0.3x");
    assert!(delta(&sim, owner).abs_diff(tick) <= 1, "the owner plays through: {}", delta(&sim, owner));

    while sim.timeline().is_some() {
        sim.step(&TickActions::NEUTRAL);
    }
    sim.step(&TickActions::NEUTRAL);
    assert_eq!((delta(&sim, owner), delta(&sim, other)), (tick, tick), "both come back at its end");
    // Over the whole run, the other lost about half a second to it, and the owner a sub-tick a step at most.
    let now = |actor| sim.actor(actor).expect("alive").clock_now.as_subticks();
    let steps = sim.tick() * tick;
    assert!(steps - now(owner) <= u64::from(CINEMATIC_TICKS), "the owner lost {}", steps - now(owner));
    assert!(steps - now(other) > 30 * tick, "the other lost {}", steps - now(other));
}

/// What a spin costs in [`costly_fight`], of a meter of [`METER`].
const SPIN_COST: u32 = 20;
const METER: u32 = 30;

/// As [`fight`], with a meter to pay the spin from, full, and a spin that lasts past its cinematic.
fn costly_fight() -> (Simulation, ActorId, ActorId) {
    let mut document = MoveSetDocument::parse(SLICE).expect("parses");
    document.fighter.as_mut().expect("the test content fights").energy =
        Some(EnergyDocument { max: METER, landed: 0, taken: 0 });
    let spin = document.moves.iter_mut().find(|mv| mv.name == "spin").expect("the test content spins");
    spin.cinematic = Some(FINISHER.to_owned());
    spin.cost = SPIN_COST;
    spin.recovery = CINEMATIC_TICKS;
    let (mut sim, owner, other) = fight_on(document.compile().expect("compiles"), true);
    assert!(sim.fill_energy(owner));
    (sim, owner, other)
}

/// Spins, and `cut`s the move short after `steps` of it.
fn cut_after(steps: u32, cut: impl FnOnce(&mut Simulation, ActorId)) -> (Simulation, ActorId, ActorId) {
    let (mut sim, owner, other) = costly_fight();
    sim.step(&press(owner, Buttons::ULTIMATE));
    for _ in 1..steps {
        sim.step(&TickActions::NEUTRAL);
    }
    assert_eq!(current(&sim, owner), Some(Name::intern("spin")));
    assert_eq!(sim.actor(owner).expect("alive").fighter.energy(), METER - SPIN_COST);
    cut(&mut sim, owner);
    sim.step(&TickActions::NEUTRAL);
    (sim, owner, other)
}

/// What cuts a fighter's move short.
type Cut = fn(&mut Simulation, ActorId);

fn stagger(sim: &mut Simulation, owner: ActorId) {
    assert!(sim.force_move(owner, Name::intern("stagger")));
    sim.step(&TickActions::NEUTRAL);
    assert_eq!(current(sim, owner), Some(Name::intern("stagger")));
}

fn move_away(sim: &mut Simulation, owner: ActorId) {
    sim.teleport(owner, Place { position: Vec3::new(5.0, 0.0, 0.0), yaw: 0.0 }).expect("alive");
    assert_eq!(sim.timeline(), None, "it's over at once, for a timeline to play from here");
}

/// A move cut short takes its cinematic with it, whatever cut it: the input it held, the world's slow time and
/// its owner's own. One cut before it could strike gives back what it cost, and one that has struck doesn't.
#[test]
fn a_move_cut_short_ends_its_cinematic() {
    let cuts: [(&str, Cut); 2] = [("forced", stagger), ("moved", move_away)];
    let tick = u64::from(SUBTICKS_PER_TICK);
    for (how, cut) in cuts {
        for (steps, energy) in [(3, METER), (60, METER - SPIN_COST)] {
            let (sim, owner, other) = cut_after(steps, cut);
            assert_eq!((sim.timeline(), sim.timeline_steps_held()), (None, 0), "{how} after {steps}");
            assert_eq!((delta(&sim, owner), delta(&sim, other)), (tick, tick), "{how} after {steps}");
            assert_eq!(
                sim.actor(owner).expect("alive").fighter.energy(),
                energy,
                "{how} after {steps}: what it cost"
            );
        }
    }

    // Its owner gone, there's no one to give anything back to.
    let (mut sim, owner, other) = costly_fight();
    sim.step(&press(owner, Buttons::ULTIMATE));
    for _ in 0..60 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert!(delta(&sim, other) < tick);
    assert!(sim.despawn(owner));
    sim.step(&TickActions::NEUTRAL);
    assert_eq!((sim.timeline(), delta(&sim, other)), (None, tick));
}

/// A forced start pays nothing, so one cut short has nothing to give back.
#[test]
fn a_forced_move_cut_short_gives_back_nothing() {
    let (mut sim, owner, _) = costly_fight();
    sim.step(&press(owner, Buttons::ULTIMATE));
    // Cut once it has struck, so what it cost stays spent, and forced again.
    for _ in 0..30 {
        sim.step(&TickActions::NEUTRAL);
    }
    stagger(&mut sim, owner);
    sim.step(&TickActions::NEUTRAL);
    assert!(sim.force_move(owner, Name::intern("spin")));
    sim.step(&TickActions::NEUTRAL);
    assert_eq!(sim.timeline().map(|run| run.owner), Some(Some(owner)), "a second one plays");
    stagger(&mut sim, owner);
    sim.step(&TickActions::NEUTRAL);
    assert_eq!(sim.timeline(), None);
    assert_eq!(sim.actor(owner).expect("alive").fighter.energy(), METER - SPIN_COST);
}

/// A cinematic longer than its move goes on past the move's own end, and an older recording's past any end.
#[test]
fn a_cinematic_outlasts_a_move_that_ends_by_itself() {
    let (mut sim, owner, _) = fight(true);
    sim.step(&press(owner, Buttons::ULTIMATE));
    for _ in 1..60 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert_eq!(current(&sim, owner), None, "the spin is over");
    assert_eq!(sim.timeline().map(|run| run.tick), Some(59));

    let (mut sim, owner, _) = costly_fight();
    sim.use_legacy_timing();
    sim.step(&press(owner, Buttons::ULTIMATE));
    stagger(&mut sim, owner);
    sim.step(&TickActions::NEUTRAL);
    assert!(sim.timeline().is_some());
    assert_eq!(sim.actor(owner).expect("alive").fighter.energy(), METER - SPIN_COST);
}

#[test]
fn a_set_naming_a_cinematic_the_fight_has_not_loaded_is_refused_as_it_is_prepared() {
    let (sim, _, _) = fight(false);
    match sim.check_cinematics() {
        Err(CinematicError::Missing { set, mv, name }) => {
            assert_eq!((set, mv.as_str(), name), (0, "spin", Name::intern(FINISHER)));
        }
        other => panic!("refused by name, not {other:?}"),
    }

    let mut sim = Simulation::new(SimConfig::default());
    sim.add_cinematic(FINISHER, cinematic()).expect("loads");
    assert!(
        matches!(sim.add_cinematic(FINISHER, cinematic()), Err(CinematicError::Taken(name)) if name == FINISHER)
    );
    let mut held = cinematic();
    held.ticks = 0;
    assert!(matches!(sim.add_cinematic("held", held), Err(CinematicError::Held(name)) if name == "held"));
}

/// A fight that skipped the check, or a move that starts while another timeline plays, plays the move and
/// counts the cinematic it couldn't play, in the checksum.
#[test]
fn a_cinematic_that_cannot_start_is_counted_and_moves_the_checksum() {
    let (mut unloaded, owner, _) = fight(false);
    unloaded.step(&press(owner, Buttons::ULTIMATE));
    assert_eq!(current(&unloaded, owner), Some(Name::intern("spin")));
    assert_eq!(unloaded.timeline(), None);
    assert_eq!(unloaded.cinematics_refused(), 1);

    // Busy: a timeline started between steps, and a move forced under it.
    let (mut busy, owner, _) = fight(true);
    let other = busy.add_timeline(cinematic()).expect("loads");
    busy.play_timeline(other).expect("plays");
    assert!(busy.force_move(owner, Name::intern("spin")));
    busy.step(&TickActions::NEUTRAL);
    assert_eq!(current(&busy, owner), Some(Name::intern("spin")));
    let progress = busy.timeline().expect("still playing");
    assert_eq!((progress.id, progress.owner), (other, None));
    assert_eq!(busy.cinematics_refused(), 1);

    // The count is in the checksum: the same spin on a set naming nothing differs only by it.
    let (mut plain, plain_owner, _) =
        fight_on(MoveSetDocument::parse(SLICE).expect("parses").compile().expect("compiles"), false);
    plain.step(&press(plain_owner, Buttons::ULTIMATE));
    assert_eq!(current(&plain, plain_owner), Some(Name::intern("spin")));
    assert_eq!(plain.cinematics_refused(), 0);
    assert_ne!(plain.checksum(), unloaded.checksum());
}

/// The player's ultimate in the arena (M3 Q3b), as `arena-ultimate` records it: the cinematic starts on the
/// move's first step with the player as its owner, holds the warrior at a fifth of its speed while the chop
/// lands for the move's 60, can't be skipped, and lets everyone go at its end.
#[test]
fn the_players_ultimate_holds_the_warrior_while_its_chop_lands() {
    let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
    let mut recording = Recording::new(scenario, scenario.config).expect("sets up");
    let player = recording.cast()[0];
    let warrior =
        recording.simulation().actors().map(|view| view.id).find(|&id| id != player).expect("a foe");
    let ultimate = recording.simulation().timelines_played();
    assert_eq!(ultimate, 0);
    let mut source = find_script("arena-ultimate").expect("listed");
    let at = source.first_press(Buttons::ULTIMATE).expect("it presses") as u32;
    while recording.recorded_ticks() <= at {
        recording.step(&mut source).expect("short");
    }
    let run = recording.simulation().timeline().expect("the ultimate's cinematic plays");
    assert_eq!((run.tick, run.ticks, run.owner), (0, ULTIMATE_TICKS, Some(player)), "2.4 s on its steps");
    assert_eq!(
        recording.simulation().actor(player).expect("alive").moves.current.map(|mv| mv.name),
        Some(Name::intern("ultimate"))
    );
    let health = recording.simulation().actor(warrior).expect("alive").fighter.health();
    assert!(
        matches!(recording.skip_timeline(500), Err(PlayError::Unskippable { .. })),
        "it can't be skipped"
    );

    let mut held = 0;
    while recording.simulation().timeline().is_some() {
        recording.step(&mut source).expect("short");
        held += u32::from(delta(recording.simulation(), warrior) < 1000);
        assert!(
            delta(recording.simulation(), player).abs_diff(1000) <= 1
                || delta(recording.simulation(), player) == 0,
            "the player plays at its own speed, or a hit's freeze holds it"
        );
    }
    assert_eq!(recording.recorded_ticks(), at + 1 + ULTIMATE_TICKS);
    assert!(held > 100, "the warrior was held for {held} steps");
    let landed = health - recording.simulation().actor(warrior).expect("alive").fighter.health();
    assert_eq!(landed, 60, "the chop landed, once");
    assert_eq!(recording.simulation().cinematics_refused(), 0);
}
