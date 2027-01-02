//! M7 I6: who has hold of whom is a fact of the fight. What begins one, what ends it for whoever holds and whoever is
//! held alike, and that it changes nothing else. See the simulation's `grabs` module.

use std::f32::consts::PI;
use std::path::Path;

use sapphire_core::Name;
use sapphire_gameplay::replay::{
    self, ARCHITECTURE, ChecksumFile, HUB_START, LiveMoves, Player, PreparedFight, Replay, SCENARIOS,
    checksums_file_name, find_scenario,
};
use sapphire_gameplay::{
    ActorActions, ActorId, ActorSpawn, Buttons, CueEvent, DEFEATED, PartyTuning, Place, SimConfig,
    Simulation, Stick, TickActions,
};
use sapphire_math::Vec3;
use sapphire_moves::MoveSetDocument;

const SEIZE: Name = Name::new("seize");

/// A party of two at the origin and a foe a metre off, face to face, each of whom one blow fells; and two who stand
/// far from them, the first with hold of the second.
struct Fight {
    sim: Simulation,
    /// On the field.
    hero: ActorId,
    /// Off it.
    second: ActorId,
    foe: ActorId,
    bystanders: [ActorId; 2],
}

impl Fight {
    fn new() -> Self {
        Self::with(1, 60)
    }

    fn with(health: u32, poise: u32) -> Self {
        let mut sim = Simulation::new(SimConfig::default());
        let frail = |mut document: MoveSetDocument| {
            let fighter = document.fighter.as_mut().expect("it fights");
            (fighter.health, fighter.poise) = (health, poise);
            Some(document.compile().expect("compiles"))
        };
        let members = frail(replay::party_document(0).expect("reads")).map(|set| sim.add_move_set(set));
        let slice = include_str!("../../sapphire_moves/test_content/slice.moves.ron");
        let others = frail(MoveSetDocument::parse(slice).expect("reads")).map(|set| sim.add_move_set(set));
        let mut spawn = |moves, x, z, yaw| {
            let position = Vec3::new(x, 0.0, z);
            sim.spawn(ActorSpawn { position, yaw, moves, ..ActorSpawn::default() }).expect("room")
        };
        let [hero, second] = [(); 2].map(|()| spawn(members, 0.0, 0.0, 0.0));
        let foe = spawn(others, 0.0, 1.0, PI);
        let bystanders = [50.0, 51.0].map(|x| spawn(others, x, 0.0, 0.0));
        sim.form_party(&[hero, second], PartyTuning { swap_cooldown: 0, rest: 0 }).expect("a good party");
        sim.step(&TickActions::NEUTRAL);
        assert!(sim.seize(bystanders[0], bystanders[1], SEIZE));
        Self { sim, hero, second, foe, bystanders }
    }

    fn press(&mut self, actor: ActorId, buttons: Buttons) {
        let mut actions = TickActions::NEUTRAL;
        actions.set(actor, ActorActions { buttons, stick: Stick::CENTER }).expect("room");
        self.sim.step(&actions);
    }

    /// Steps until `victim` falls, `striker` having struck it.
    fn fell(&mut self, striker: ActorId, victim: ActorId) {
        self.press(striker, Buttons::LIGHT);
        for _ in 0..60 {
            if self.sim.actor(victim).expect("there").fighter.is_defeated() {
                assert!(self.sim.cues().any(|CueEvent { cue, .. }| cue == DEFEATED), "in that very step");
                return;
            }
            self.sim.step(&TickActions::NEUTRAL);
        }
        panic!("the blow never landed");
    }
}

/// Each grab there is, as who holds and whom.
fn grabs(sim: &Simulation) -> Vec<(ActorId, ActorId)> {
    sim.actors().filter_map(|actor| Some((actor.id, actor.seizes?.whom))).collect()
}

/// Has the hero take hold of the foe, and in another fight the foe of the hero, and `end` it in each: it's over at
/// once, the bystanders' goes on, and nothing is left of it, so the fight is one that never had it.
fn ends(what: &str, end: impl Fn(&mut Fight)) {
    for hero_holds in [true, false] {
        let [mut fight, mut without] = [(); 2].map(|()| Fight::new());
        let (holder, whom) = if hero_holds { (fight.hero, fight.foe) } else { (fight.foe, fight.hero) };
        assert!(fight.sim.seize(holder, whom, SEIZE));
        fight.sim.step(&TickActions::NEUTRAL);
        without.sim.step(&TickActions::NEUTRAL);
        let bystanders = (fight.bystanders[0], fight.bystanders[1]);
        assert_eq!(grabs(&fight.sim), [(holder, whom), bystanders], "it goes on by itself");
        assert_ne!(fight.sim.checksum(), without.sim.checksum());
        end(&mut fight);
        end(&mut without);
        assert_eq!(grabs(&fight.sim), [bystanders], "{what}, when it's the hero who holds: {hero_holds}");
        assert_eq!(fight.sim.checksum(), without.sim.checksum(), "{what}, {hero_holds}");
    }
}

#[test]
fn a_grab_says_whom_since_when_and_by_what_until_its_let_go_of() {
    let Fight { mut sim, hero, foe, .. } = Fight::new();
    let tick = sim.tick();
    assert!(sim.seize(foe, hero, SEIZE));
    for _ in 0..30 {
        let seizes = sim.actor(foe).expect("there").seizes.expect("it holds");
        assert_eq!((seizes.whom, seizes.since, seizes.by), (hero, tick, SEIZE));
        assert_eq!(sim.actor(hero).expect("there").seizes, None, "it's said of whoever holds");
        sim.step(&TickActions::NEUTRAL);
    }
    assert!(!sim.release(hero), "who's held has nobody to let go of");
    assert!(sim.release(foe));
    assert_eq!(sim.actor(foe).expect("there").seizes, None);
    assert!(!sim.release(foe), "once");
}

/// What tells presentation to let one hold go and begin another, when it only looks once both are done.
#[test]
fn a_new_grab_of_the_same_one_is_another() {
    let Fight { mut sim, hero, foe, .. } = Fight::new();
    assert!(sim.seize(foe, hero, SEIZE));
    let first = sim.actor(foe).expect("there").seizes;
    sim.step(&TickActions::NEUTRAL);
    assert!(sim.release(foe) && sim.seize(foe, hero, SEIZE));
    assert_ne!(sim.actor(foe).expect("there").seizes, first);
}

#[test]
fn a_grab_that_cant_be_is_refused_and_changes_nothing() {
    let mut fight = Fight::new();
    let [hero, second, foe] = [fight.hero, fight.second, fight.foe];
    let [holds, held] = fight.bystanders;
    let gone = fight.sim.spawn(ActorSpawn::default()).expect("room");
    assert!(fight.sim.despawn(gone));
    let refused = |fight: &mut Fight, rows: &[(&str, ActorId, ActorId)]| {
        let before = fight.sim.checksum();
        for &(what, holder, whom) in rows {
            assert!(!fight.sim.seize(holder, whom, SEIZE), "{what}");
            assert_eq!(fight.sim.checksum(), before, "{what}");
        }
    };
    let rows = [
        ("oneself", foe, foe),
        ("somebody who's gone", foe, gone),
        ("by somebody who's gone", gone, foe),
        ("somebody off the field", foe, second),
        ("by somebody off the field", second, foe),
        ("a second one", holds, foe),
        ("the same one again", holds, held),
    ];
    refused(&mut fight, &rows);
    fight.fell(hero, foe);
    refused(&mut fight, &[("the fallen", hero, foe), ("by the fallen", foe, hero)]);

    // Two may hold one, and two each other.
    assert!(fight.sim.seize(hero, held, SEIZE) && fight.sim.seize(held, holds, SEIZE));
    assert_eq!(grabs(&fight.sim), [(hero, held), (holds, held), (held, holds)]);
}

#[test]
fn a_teleport_of_either_ends_a_grab() {
    let away = Place { position: Vec3::X * 5.0, yaw: 0.0 };
    ends("the hero's teleport", |fight| fight.sim.teleport(fight.hero, away).expect("it can"));
    ends("the foe's teleport", |fight| fight.sim.teleport(fight.foe, away).expect("it can"));
}

#[test]
fn a_defeat_of_either_ends_a_grab_in_its_step() {
    ends("the hero's defeat", |fight| fight.fell(fight.foe, fight.hero));
    ends("the foe's defeat", |fight| fight.fell(fight.hero, fight.foe));
}

/// Whoever comes in stands where the one who was held did, and isn't held.
#[test]
fn a_swap_out_of_it_ends_a_grab() {
    ends("the hero's swap", |fight| {
        fight.press(fight.hero, Buttons::SWAP);
        assert_eq!(fight.sim.party().active(), Some(fight.second));
    });
}

/// As does forming a party of somebody who then isn't on the field.
#[test]
fn a_party_that_forms_ends_the_grabs_of_those_it_puts_off_the_field() {
    for member_holds in [true, false] {
        let mut sim = Simulation::new(SimConfig::default());
        let moves = Some(sim.add_move_set(replay::party_moves(0).expect("compiles")));
        let [first, second, other] =
            [(); 3].map(|()| sim.spawn(ActorSpawn { moves, ..ActorSpawn::default() }).expect("room"));
        let (holder, whom) = if member_holds { (second, other) } else { (other, second) };
        assert!(sim.seize(holder, whom, SEIZE) && sim.seize(first, other, SEIZE));
        sim.form_party(&[first, second], PartyTuning { swap_cooldown: 0, rest: 0 }).expect("a good party");
        assert_eq!(grabs(&sim), [(first, other)], "the first member stays");
    }
}

#[test]
fn a_despawn_of_either_ends_a_grab() {
    ends("the hero's despawn", |fight| assert!(fight.sim.despawn(fight.hero)));
    ends("the foe's despawn", |fight| assert!(fight.sim.despawn(fight.foe)));
}

#[test]
fn a_zones_entry_ends_a_grab() {
    let scenario = find_scenario(&SCENARIOS, "zone-trip").expect("listed");
    for traveller_holds in [true, false] {
        let (mut sim, cast) = scenario.start(scenario.config).expect("it sets up");
        let (holder, whom) = if traveller_holds { (cast[0], cast[1]) } else { (cast[1], cast[0]) };
        assert!(sim.seize(holder, whom, SEIZE));
        sim.enter_zone(HUB_START, cast[0]).expect("it can");
        assert_eq!(grabs(&sim), []);
        assert!(sim.actor(cast[0]).is_some());
    }
}

#[test]
fn a_restart_ends_a_grab() {
    for player_holds in [true, false] {
        let seize = |sim: &mut Simulation, cast: &[ActorId]| {
            let (holder, whom) = if player_holds { (cast[0], cast[1]) } else { (cast[1], cast[0]) };
            assert!(sim.seize(holder, whom, SEIZE));
            Ok(())
        };
        let prepared = PreparedFight::new(false).expect("prepares");
        let mut fight = prepared
            .start_resettable_with_setup(SimConfig::default(), &LiveMoves::default(), seize)
            .expect("it sets up");
        let mut fresh =
            prepared.start_resettable(SimConfig::default(), &LiveMoves::default()).expect("it sets up");
        fight.step(&TickActions::NEUTRAL);
        assert_eq!(grabs(&fight).len(), 1);
        fight.restart().expect("it can");
        for _ in 0..30 {
            assert!(fight.actors().eq(fresh.actors()), "everyone is as in a fight that never had one");
            assert_eq!(fight.checksum(), fresh.checksum());
            fight.step(&TickActions::NEUTRAL);
            fresh.step(&TickActions::NEUTRAL);
        }
    }
}

/// Somebody in more than one grab is out of all of them at once, and everybody else's go on. What's left is what would
/// have been without theirs, so none is left of somebody who's gone and whom no view would show.
#[test]
fn whoever_is_in_several_grabs_is_out_of_them_all() {
    type End = fn(&mut Simulation, ActorId);
    let ends: [(&str, End); 2] = [
        ("a teleport", |sim, actor| {
            sim.teleport(actor, Place { position: Vec3::X * 5.0, yaw: 0.0 }).expect("it can");
        }),
        ("a despawn", |sim, actor| assert!(sim.despawn(actor))),
    ];
    // The first holds the second, who holds the third; the fourth holds the second too, and the fifth the first.
    let all = [(0, 1), (1, 2), (3, 1), (4, 0)];
    for (what, end) in ends {
        for ended in 0..5 {
            let run = |begun: &[(usize, usize)]| {
                let mut sim = Simulation::new(SimConfig::default());
                let actors = [(); 5].map(|()| sim.spawn(ActorSpawn::default()).expect("room"));
                for &(holder, whom) in begun {
                    assert!(sim.seize(actors[holder], actors[whom], SEIZE));
                }
                sim.step(&TickActions::NEUTRAL);
                end(&mut sim, actors[ended]);
                let place = |id| actors.iter().position(|&actor| actor == id).expect("one of them");
                let left: Vec<_> =
                    grabs(&sim).into_iter().map(|(holder, whom)| (place(holder), place(whom))).collect();
                (left, sim.checksum())
            };
            let others: Vec<_> =
                all.into_iter().filter(|&(holder, whom)| holder != ended && whom != ended).collect();
            let (left, checksum) = run(&all);
            assert_eq!(left, others, "{what} of {ended}");
            assert_eq!(checksum, run(&others).1, "{what} of {ended}");
        }
    }
}

/// Only what fells somebody ends a grab: whoever is struck still holds or is held, with their poise broken too.
#[test]
fn a_blow_ends_no_grab() {
    for (poise, breaks) in [(60, 0), (1, 1)] {
        for struck_holds in [true, false] {
            let mut fight = Fight::with(300, poise);
            let [hero, foe] = [fight.hero, fight.foe];
            let (holder, whom) = if struck_holds { (foe, hero) } else { (hero, foe) };
            assert!(fight.sim.seize(holder, whom, SEIZE));
            let seizes = fight.sim.actor(holder).expect("there").seizes;
            fight.press(hero, Buttons::LIGHT);
            for _ in 0..120 {
                assert_eq!(fight.sim.actor(holder).expect("there").seizes, seizes, "{poise}, {struck_holds}");
                fight.sim.step(&TickActions::NEUTRAL);
            }
            let stats = fight.sim.stats();
            assert_eq!((stats.hits_applied, stats.poise_breaks), (1, breaks), "{poise}, {struck_holds}");
        }
    }
}

/// Recordings in which everyone has hold of the next from early on, until they fall or nearly to the end, reach every
/// checksum they hold while nobody does, and no other while somebody does: so nothing in a step reads a grab, and a run
/// without one writes what it always has. The replay suite holds every recording to the second half of that.
#[test]
fn a_checksum_without_a_grab_is_the_old_one() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays");
    let text = std::fs::read_to_string(directory.join(checksums_file_name(ARCHITECTURE))).expect("committed");
    let recorded = ChecksumFile::parse(&text).expect("it reads");
    for name in ["melee-sweep", "arena-fight-still", "arena-fight-won"] {
        let bytes = std::fs::read(directory.join(format!("{name}.sreplay"))).expect("committed");
        let replay = Replay::decode(&bytes).expect("it reads");
        let [mut plain, mut grabbed] =
            [(); 2].map(|()| Player::new(replay.clone(), &SCENARIOS).expect("it starts"));
        let everyone: Vec<ActorId> = grabbed.simulation().actors().map(|actor| actor.id).collect();
        let (from, to) = (10, u64::from(replay.ticks()) - 10);
        let mut held = 0;
        loop {
            let tick = plain.simulation().tick();
            for (index, &holder) in everyone.iter().enumerate() {
                let next = everyone[(index + 1) % everyone.len()];
                assert!(tick != from || grabbed.simulation_mut().seize(holder, next, SEIZE));
                let holds = grabbed.simulation().actor(holder).is_some_and(|actor| actor.seizes.is_some());
                assert!(tick != to || grabbed.simulation_mut().release(holder) == holds);
            }
            let nobody = grabs(grabbed.simulation()).is_empty();
            held += u32::from(!nobody);
            let same = plain.simulation().checksum() == grabbed.simulation().checksum();
            assert_eq!(same, nobody, "{name} at tick {tick}");
            let more = plain.step();
            assert_eq!(grabbed.step(), more);
            if !more {
                break;
            }
        }
        assert!(held > 100, "{name}: {held}");
        let trail = plain.finish().trail;
        assert_eq!(recorded.get(name).expect("recorded").first_difference(&trail), None, "{name}");
    }
}
