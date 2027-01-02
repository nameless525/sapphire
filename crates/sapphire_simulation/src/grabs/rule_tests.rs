//! The rule of a move that catches, on a made-up set: the slice's, with a `seize` that catches from its 12th tick to its
//! 18th, a `seize_hold` and a `seize_lost`. Each test says how long something lasts in steps, as the rule's numbers
//! have it.

use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::Vec3;
use sapphire_moves::{ControllerProfile, GrabDef, GrabDocument, MoveDocument, MoveDrive, MoveSetDocument};
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_time::ScaleSource;
use sapphire_zone::{EncounterDocument, Zone, ZoneDocument, ZoneGeometry};

use crate::controller::{CharacterController, TraversalMode};
use crate::grabs::Grabs;
use crate::movement::ActorTransform;
use crate::moves::{MoveOutput, MoveRunner};
use crate::{
    ActorActions, ActorId, ActorSpawn, ActorTable, ActorView, BrainState, Buttons, Faction, MoveLibrary,
    MoveSetId, PartyTuning, SimConfig, Simulation, Stick, TickActions, ZoneCast, fixtures,
};

const SEIZE: Name = Name::new("seize");
const HOLD: Name = Name::new("seize_hold");
const LOST: Name = Name::new("seize_lost");

/// 90 ticks at most, 15 off for each press, caught within 1.1 m, free past 1.4 m, and spared for 120 ticks after.
fn row() -> GrabDocument {
    GrabDocument {
        catches: "seize".to_owned(),
        holds: "seize_hold".to_owned(),
        lets_go: "seize_lost".to_owned(),
        ticks: 90,
        reach: 1.1,
        past: 1.4,
        press: 15,
        spares: 120,
    }
}

/// The slice's moves and the three.
fn moves() -> MoveSetDocument {
    let mut document = fixtures::slice();
    let seize = include_str!("../../../sapphire_moves/test_content/seize.moves.ron");
    let seize = MoveSetDocument::parse(seize).unwrap();
    document.intents.extend(seize.intents);
    document.neutral.extend(seize.neutral);
    document.moves.extend(seize.moves);
    document
}

fn the_move<'a>(document: &'a mut MoveSetDocument, name: &str) -> &'a mut MoveDocument {
    document.moves.iter_mut().find(|mv| mv.name == name).unwrap()
}

fn compiled(moves: &MoveSetDocument, row: GrabDocument) -> Vec<GrabDef> {
    let mut kind = fixtures::enemy();
    kind.grabs = vec![row];
    kind.compile_grabs(moves).unwrap()
}

/// Loads a set that catches by `row`.
fn add(sim: &mut Simulation, document: &MoveSetDocument, row: GrabDocument) -> MoveSetId {
    let set = sim.add_move_set(document.compile().unwrap());
    sim.set_grabs(set, compiled(document, row)).unwrap();
    set
}

fn entity(sim: &Simulation, id: ActorId) -> Entity {
    sim.world().resource::<ActorTable>().entity(id).unwrap()
}

fn view(sim: &Simulation, id: ActorId) -> ActorView {
    sim.actor(id).unwrap()
}

/// The move somebody is in.
fn plays(sim: &Simulation, id: ActorId) -> Option<Name> {
    let runner = sim.world().get::<MoveRunner>(entity(sim, id)).unwrap();
    runner.running_name(sim.world().resource::<MoveLibrary>())
}

/// Whom somebody has hold of.
fn holds(sim: &Simulation, id: ActorId) -> Option<ActorId> {
    view(sim, id).seizes.map(|seizes| seizes.whom)
}

fn put(sim: &mut Simulation, id: ActorId, position: Vec3) {
    let entity = entity(sim, id);
    sim.ecs_mut().world_mut().get_mut::<ActorTransform>(entity).unwrap().position = position;
}

fn pressing(actor: ActorId, buttons: Buttons, stick: Stick) -> TickActions {
    let mut actions = TickActions::NEUTRAL;
    actions.set(actor, ActorActions { buttons, stick }).unwrap();
    actions
}

fn facing(z: f32) -> f32 {
    if z > 0.0 { std::f32::consts::PI } else { 0.0 }
}

/// A party of two at the origin; a foe who catches, a metre off and facing them; and another like that one, who only
/// strikes, out of reach until [`Fight::blow`].
struct Fight {
    sim: Simulation,
    hero: ActorId,
    foe: ActorId,
    ally: ActorId,
    set: MoveSetId,
}

impl Fight {
    fn new() -> Self {
        Self::with(&moves(), row(), 1.0, |_| {})
    }

    fn with(
        foes: &MoveSetDocument,
        row: GrabDocument,
        away: f32,
        change: impl Fn(&mut MoveSetDocument),
    ) -> Self {
        let mut sim = Simulation::new(SimConfig::default());
        let mut members = fixtures::party(1);
        members.fighter.as_mut().unwrap().health = 1000;
        change(&mut members);
        let members = sim.add_move_set(members.compile().unwrap());
        let set = add(&mut sim, foes, row);
        let mut spawn = |moves, side, position: Vec3, yaw| {
            let faction = Faction::new(side).unwrap();
            let moves = Some(moves);
            sim.spawn(ActorSpawn { position, yaw, moves, faction, ..ActorSpawn::default() }).unwrap()
        };
        let [hero, second] = [(); 2].map(|()| spawn(members, 1, Vec3::ZERO, 0.0));
        let foe = spawn(set, 2, Vec3::Z * away, facing(away));
        let ally = spawn(set, 2, Vec3::X * 5.0, -std::f32::consts::FRAC_PI_2);
        sim.form_party(&[hero, second], PartyTuning { swap_cooldown: 0, rest: 0 }).unwrap();
        Self { sim, hero, foe, ally, set }
    }

    fn step(&mut self, buttons: Buttons) {
        let actor = self.sim.party().active().unwrap();
        self.sim.step(&pressing(actor, buttons, Stick::CENTER));
    }

    /// Has the foe's ally come beside the hero and strike them with what `intent` starts.
    fn blow(&mut self, intent: &str) {
        put(&mut self.sim, self.ally, Vec3::X * 0.9);
        assert!(self.sim.press_intent(self.ally, Name::new(intent)));
    }

    /// Steps until the foe has caught the hero, which their move does as it reaches its 12th tick: the 12th step.
    fn caught() -> Self {
        let mut fight = Self::new();
        fight.catch();
        fight
    }

    fn catch(&mut self) {
        assert!(self.sim.press_intent(self.foe, SEIZE));
        for step in 1..=12 {
            assert_eq!(holds(&self.sim, self.foe), None, "before step {step}");
            self.step(Buttons::NONE);
        }
        let tick = self.sim.tick();
        let seizes = view(&self.sim, self.foe).seizes.expect("it caught them");
        assert_eq!((seizes.whom, seizes.by, seizes.until), (self.hero, SEIZE, Some(seizes.since + 90)));
        assert!(tick - seizes.since <= 1, "it began in the step that's just been");
    }
}

/// How one ends: what's done before each step after the one that caught, by its number from 1, and what it comes to.
struct End {
    what: &'static str,
    /// What the hero presses in that step.
    press: fn(u32) -> Buttons,
    act: fn(&mut Fight, u32),
    /// The step that it's over after, if that's written down, or else the one that its first blow landed in which does it.
    over: Option<u32>,
    /// What whoever held plays from then on.
    then: &'static [&'static str],
}

const NOTHING: fn(u32) -> Buttons = |_| Buttons::NONE;
const STAND: fn(&mut Fight, u32) = |_, _| {};

/// Each end by itself, on the step that the rule says, and what whoever held does then: lets go, or takes the blow that
/// did it, and never both.
#[test]
fn each_end_comes_on_its_step_and_whoever_held_lets_go_once() {
    let ends = [
        End { what: "its time", press: NOTHING, act: STAND, over: Some(90), then: &["seize_lost"] },
        End {
            what: "one press",
            press: |step| if step == 1 { Buttons::DODGE } else { Buttons::NONE },
            act: STAND,
            over: Some(75),
            then: &["seize_lost"],
        },
        End {
            what: "a press held down is one",
            press: |step| if step >= 20 { Buttons::DODGE } else { Buttons::NONE },
            act: STAND,
            over: Some(75),
            then: &["seize_lost"],
        },
        End {
            what: "a press every other step",
            // The sixth is on the 11th step, and takes the last of it.
            press: |step| if step % 2 == 1 { Buttons::DODGE } else { Buttons::NONE },
            act: STAND,
            over: Some(11),
            then: &["seize_lost"],
        },
        End {
            what: "jumping is no dodge",
            press: |step| if step % 2 == 1 { Buttons::JUMP } else { Buttons::NONE },
            act: STAND,
            over: Some(90),
            then: &["seize_lost"],
        },
        End {
            what: "1.39 m off, and then 1.41",
            press: NOTHING,
            act: |fight, step| {
                let hero = fight.hero;
                put(&mut fight.sim, hero, Vec3::NEG_Z * if step < 30 { 0.39 } else { 0.41 });
            },
            over: Some(30),
            then: &["seize_lost"],
        },
        End {
            what: "1.39 m up, and then 1.41",
            press: NOTHING,
            act: |fight, step| {
                let hero = fight.hero;
                put(&mut fight.sim, hero, Vec3::Y * if step < 30 { 1.39 } else { 1.41 });
            },
            over: Some(30),
            then: &["seize_lost"],
        },
        End {
            what: "as far down",
            press: NOTHING,
            act: |fight, step| {
                let hero = fight.hero;
                put(&mut fight.sim, hero, Vec3::NEG_Y * if step < 30 { 1.39 } else { 1.41 });
            },
            over: Some(30),
            then: &["seize_lost"],
        },
        End {
            what: "a light blow on who holds: its time, as if there had been none",
            press: |step| if step == 5 { Buttons::LIGHT } else { Buttons::NONE },
            act: STAND,
            over: Some(90),
            then: &["seize_lost"],
        },
        End {
            what: "their move is cut",
            press: NOTHING,
            act: |fight, step| {
                if step == 10 {
                    assert!(fight.sim.force_move(fight.foe, Name::new("flinch")));
                }
            },
            over: Some(10),
            then: &["flinch"],
        },
        End {
            what: "a swap",
            press: |step| if step == 10 { Buttons::SWAP } else { Buttons::NONE },
            act: STAND,
            over: Some(10),
            then: &["seize_lost"],
        },
        End {
            what: "a teleport of who's held",
            press: NOTHING,
            act: |fight, step| {
                if step == 10 {
                    let place = crate::Place { position: Vec3::X * -9.0, yaw: 0.0 };
                    fight.sim.teleport(fight.hero, place).unwrap();
                }
            },
            over: Some(10),
            then: &["seize_lost"],
        },
        End {
            what: "a live edit that takes what follows away: what they're in plays on",
            press: NOTHING,
            act: |fight, step| {
                if step == 10 {
                    let mut edited = moves();
                    edited.moves.retain(|mv| mv.name != "seize_lost");
                    fight.sim.replace_move_set(fight.set, edited.compile().unwrap()).unwrap();
                }
            },
            over: Some(10),
            then: &[],
        },
        End {
            // Two light ones are absorbed on the way: 8 and 10 of poise under a threshold of 12. The third takes 18.
            what: "the third blow of a string, on who holds",
            press: |step| if step % 2 == 1 { Buttons::LIGHT } else { Buttons::NONE },
            act: STAND,
            over: None,
            then: &["stagger"],
        },
        End {
            what: "a heavy blow on who's held",
            press: NOTHING,
            act: |fight, step| {
                if step == 5 {
                    fight.blow("heavy");
                }
            },
            over: None,
            then: &["seize_lost"],
        },
    ];
    for End { what, press, act, over, then } in ends {
        let mut fight = Fight::caught();
        let hero = fight.hero;
        let absorbed = fight.sim.stats().hits_absorbed;
        let mut ended = None;
        let mut after = Vec::new();
        for step in 1..=170 {
            act(&mut fight, step);
            let blows = fight.sim.stats().hits_applied - (fight.sim.stats().hits_absorbed - absorbed);
            // What was down as it ended stays down, which is no new press of anything.
            fight.step(press(ended.unwrap_or(step)));
            let stats = fight.sim.stats();
            let landed = stats.hits_applied - (stats.hits_absorbed - absorbed) > blows;
            let held = holds(&fight.sim, fight.foe) == Some(hero);
            if ended.is_none() && !held {
                assert!(over.is_some() || landed, "{what}: on the step that the blow landed in");
                ended = Some(step);
            }
            let now = plays(&fight.sim, fight.foe);
            if let Some(ended) = ended {
                assert_eq!(
                    holds(&fight.sim, fight.foe),
                    None,
                    "{what}: it's over for good, for whoever came in too"
                );
                // What's forced starts with the next step.
                if step > ended && now.is_some() && now != Some(HOLD) && after.last() != Some(&now) {
                    after.push(now);
                }
                assert!(step == ended || over.is_none() || then.is_empty() || now != Some(HOLD), "{what}");
            } else {
                assert_eq!(now, Some(HOLD), "{what}, step {step}");
                assert!(!landed, "{what}: nothing that lets it go on was counted as what ends it");
            }
            let dodge = Some(Name::new("dodge"));
            assert_ne!(plays(&fight.sim, hero), dodge, "{what}, step {step}: no press of it is a dodge");
        }
        assert!(ended.is_some(), "{what}: it never ended");
        assert!(over.is_none() || ended == over, "{what}: over after {ended:?}, not {over:?}");
        let then: Vec<_> = then.iter().map(|&name| Some(Name::new(name))).collect();
        assert_eq!(after, then, "{what}");
    }
}

/// A light blow on whoever is held leaves them held, unless it's the one that breaks their poise. Whoever falls is out
/// of it, and the one who held lets go; whoever falls holding only falls.
#[test]
fn what_a_blow_on_either_comes_to() {
    type Change = fn(&mut MoveSetDocument);
    let as_it_is: Change = |_| {};
    let frail: Change = |m| m.fighter.as_mut().unwrap().health = 1;
    let unsteady: Change = |m| m.fighter.as_mut().unwrap().poise = 1;
    // The hero's moves, the foe's, whether it's the hero who's struck, and what the foe plays then, if it's over.
    let rows = [
        ("a light one on who's held", as_it_is, as_it_is, true, None),
        ("one that breaks their poise", unsteady, as_it_is, true, Some("seize_lost")),
        ("one that fells them", frail, as_it_is, true, Some("seize_lost")),
        ("a light one on who holds", as_it_is, as_it_is, false, None),
        ("one that breaks their poise", as_it_is, unsteady, false, Some("dazed")),
        ("one that fells them", as_it_is, frail, false, Some("defeat")),
    ];
    for (what, members, foes, on_held, then) in rows {
        let mut document = moves();
        foes(&mut document);
        let mut fight = Fight::with(&document, row(), 1.0, members);
        fight.catch();
        if on_held {
            fight.blow("light");
        } else {
            assert!(fight.sim.press_intent(fight.hero, Name::new("light")));
        }
        let before = fight.sim.stats().hits_applied;
        while fight.sim.stats().hits_applied == before {
            assert_eq!(holds(&fight.sim, fight.foe), Some(fight.hero), "{what}: until it lands");
            fight.step(Buttons::NONE);
        }
        assert_eq!(holds(&fight.sim, fight.foe).is_some(), then.is_none(), "{what}: in the step it lands in");
        for _ in 0..5 {
            fight.step(Buttons::NONE);
            let name = Name::new(then.unwrap_or("seize_hold"));
            assert_eq!(plays(&fight.sim, fight.foe), Some(name), "{what}");
        }
    }
}

/// On a clock of twice the world's speed, what plays while it holds is over before the grab's time is. They let go then.
#[test]
fn what_runs_out_early_lets_go_as_well() {
    let mut fight = Fight::caught();
    let entity = entity(&fight.sim, fight.foe);
    let mut clock = fight.sim.ecs_mut().world_mut().get_mut::<EntityClock>(entity).unwrap();
    clock.0.push_scale(ScaleSource::Gameplay, 2000).unwrap();
    for step in 1..=65 {
        fight.step(Buttons::NONE);
        // `seize_hold` is 120 ticks long.
        assert_eq!(holds(&fight.sim, fight.foe).is_some(), step < 60, "step {step}");
        let plays = plays(&fight.sim, fight.foe);
        let wanted = if step < 60 { Some(HOLD) } else { (step > 60).then_some(LOST) };
        assert_eq!(plays, wanted, "step {step}");
    }
}

/// An attack that flies plays for whoever is held, but its table doesn't own their height: they'd hang in the air.
#[test]
fn whoever_is_held_does_not_fly() {
    let mut fight = Fight::with(&moves(), row(), 1.0, |m| the_move(m, "light_1").drive = MoveDrive::Flight);
    let hero = entity(&fight.sim, fight.hero);
    let flies = |fight: &Fight| fight.sim.world().get::<MoveOutput>(hero).unwrap().flight;
    for caught in [false, true] {
        if caught {
            fight.catch();
        }
        assert!(fight.sim.press_intent(fight.hero, Name::new("light")));
        fight.step(Buttons::NONE);
        fight.step(Buttons::NONE);
        assert_eq!(plays(&fight.sim, fight.hero), Some(Name::new("light_1")));
        assert_eq!(flies(&fight), !caught);
        // Until it's over.
        for _ in 0..60 {
            fight.step(Buttons::NONE);
        }
    }
}

/// Two who catch each other in one step both hold, and it ends for both on the same one.
#[test]
fn two_can_catch_each_other() {
    let mut sim = Simulation::new(SimConfig::default());
    let set = add(&mut sim, &moves(), row());
    let pair = [(0.0, 1), (1.0, 2)].map(|(z, side)| {
        let (position, yaw) = (Vec3::Z * z, facing(z));
        let faction = Faction::new(side).unwrap();
        sim.spawn(ActorSpawn { position, yaw, moves: Some(set), faction, ..ActorSpawn::default() }).unwrap()
    });
    for id in pair {
        assert!(sim.press_intent(id, SEIZE));
    }
    for step in 1..=150 {
        sim.step(&TickActions::NEUTRAL);
        let both = [holds(&sim, pair[0]), holds(&sim, pair[1])];
        let held = (12..102).contains(&step);
        assert_eq!(both, if held { [Some(pair[1]), Some(pair[0])] } else { [None; 2] }, "step {step}");
    }
}

/// Of two who catch one, the nearer has them, whoever came first, and at the same distance whoever did. The other has
/// missed: their move plays out.
#[test]
fn of_two_who_catch_one_the_nearer_has_them() {
    for (places, nearer) in [([1.0, -0.9], Some(1)), ([0.9, -1.0], Some(0)), ([1.0, -1.0], None)] {
        for first in [0, 1] {
            let mut sim = Simulation::new(SimConfig::default());
            let set = add(&mut sim, &moves(), row());
            let mut spawn = |z: f32, yaw, side| {
                let faction = Faction::new(side).unwrap();
                let position = Vec3::Z * z;
                sim.spawn(ActorSpawn { position, yaw, moves: Some(set), faction, ..ActorSpawn::default() })
                    .unwrap()
            };
            // The one who's caught comes first, last, and between them, by turns: it's all the same.
            let mut foes = [None; 2];
            foes[first] = Some(spawn(places[first], facing(places[first]), 2));
            let caught = spawn(0.0, 0.0, 1);
            foes[1 - first] = Some(spawn(places[1 - first], facing(places[1 - first]), 2));
            let foes = foes.map(Option::unwrap);
            for foe in foes {
                assert!(sim.press_intent(foe, SEIZE));
            }
            for _ in 0..12 {
                sim.step(&TickActions::NEUTRAL);
            }
            let has = nearer.unwrap_or(first);
            assert_eq!(holds(&sim, foes[has]), Some(caught), "{places:?}, {first} first");
            assert_eq!(holds(&sim, foes[1 - has]), None, "{places:?}, {first} first");
            sim.step(&TickActions::NEUTRAL);
            assert_eq!([plays(&sim, foes[has]), plays(&sim, foes[1 - has])], [Some(HOLD), Some(SEIZE)]);
        }
    }
}

/// What a touch doesn't catch: somebody over 1.1 m off, somebody over 1.4 m higher or lower, somebody behind whoever
/// swings, and somebody in the air of a mantle or in the water. And once re-armed, somebody who was too far and has come nearer.
#[test]
fn who_is_too_far_or_behind_or_in_the_air_is_not_caught() {
    type Change = fn(&mut MoveSetDocument);
    let nothing: Change = |_| {};
    let behind: Change = |m| {
        for key in &mut the_move(m, "seize").motion.paths[0].keys {
            key.offset[2] = -key.offset[2];
        }
    };
    let rearmed: Change = |m| the_move(m, "seize").hitboxes[0].rearm = vec![13, 14, 15, 16, 17];
    let flying: Change = |m| the_move(m, "stagger").drive = MoveDrive::Flight;
    // Foe's moves, hero's, how far away the foe is, whether they turn their back, where the hero goes after the touch,
    // and whether it catches.
    let rows = [
        ("a metre", nothing, nothing, 1.0, false, None, true),
        ("1.09 m", nothing, nothing, 1.09, false, None, true),
        ("1.11 m", nothing, nothing, 1.11, false, None, false),
        ("too far as it touched, then nearer", nothing, nothing, 1.11, false, Some(0.2), false),
        ("the same, re-armed", rearmed, nothing, 1.11, false, Some(0.2), true),
        ("behind", behind, nothing, 1.0, true, None, false),
        ("not in the air of a mantle", nothing, flying, 1.0, false, None, true),
        ("in it", nothing, flying, 1.0, false, None, false),
    ];
    for (what, foes, members, away, back, nearer, caught) in rows {
        let mut document = moves();
        foes(&mut document);
        let mut fight = Fight::with(&document, row(), away, members);
        let Fight { hero, foe, .. } = fight;
        if back {
            let entity = entity(&fight.sim, foe);
            fight.sim.ecs_mut().world_mut().get_mut::<ActorTransform>(entity).unwrap().yaw = 0.0;
        }
        if what == "in it" {
            assert!(fight.sim.force_move(hero, Name::new("stagger")));
        }
        assert!(fight.sim.press_intent(foe, SEIZE));
        let mut touched = 0;
        let mut ever = false;
        for step in 1..=40 {
            fight.step(Buttons::NONE);
            touched += fight.sim.hits().events().len();
            ever |= holds(&fight.sim, foe).is_some();
            if let (12, Some(nearer)) = (step, nearer) {
                assert!(!ever, "{what}: not yet");
                put(&mut fight.sim, hero, Vec3::Z * nearer);
            }
        }
        assert!(touched > 0, "{what}: it touched them");
        assert_eq!(ever, caught, "{what}");
    }

    for mode in [TraversalMode::None, TraversalMode::Swimming, TraversalMode::Diving] {
        let mut fight = Fight::new();
        let entity = entity(&fight.sim, fight.hero);
        let mut controller = fight.sim.ecs_mut().world_mut().get_mut::<CharacterController>(entity).unwrap();
        controller.state.traversal = mode;
        assert!(fight.sim.press_intent(fight.foe, SEIZE));
        let mut ever = false;
        for _ in 0..40 {
            fight.step(Buttons::NONE);
            ever |= holds(&fight.sim, fight.foe).is_some();
        }
        assert_eq!(ever, mode == TraversalMode::None, "{mode:?}");
    }
}

/// A dodge goes through it, and it's no perfect one: only a swing with an attack makes one, as the same move with one
/// does at the same moment.
#[test]
fn a_dodge_goes_through_it_and_is_not_a_perfect_one() {
    for (attack, dodges, perfect) in [(false, true, 0), (true, true, 1), (false, false, 0)] {
        let mut document = moves();
        let blow = the_move(&mut document, "light_1").hitboxes[0].attack.clone();
        if attack {
            // Beside it, so that there's still one that catches.
            let hand = the_move(&mut document, "seize").hitboxes[0].clone();
            let blow = sapphire_moves::HitboxDocument { name: "blow".to_owned(), attack: blow, ..hand };
            the_move(&mut document, "seize").hitboxes.push(blow);
        }
        let mut fight = Fight::with(&document, row(), 1.0, |_| {});
        assert!(fight.sim.press_intent(fight.foe, SEIZE));
        let mut ever = false;
        for step in 1..=40 {
            fight.step(if dodges && step == 11 { Buttons::DODGE } else { Buttons::NONE });
            ever |= holds(&fight.sim, fight.foe).is_some();
        }
        assert_eq!(ever, !dodges, "{attack}, {dodges}");
        assert_eq!(fight.sim.stats().perfect_dodges, perfect, "{attack}, {dodges}");
    }
}

/// A dodge pressed a moment too late to go through it doesn't start, or not again, and is the first press against the
/// hold: one in the step of the catch, which is the 12th, and one that still waits for its window then. Once, whatever
/// they pressed before it.
#[test]
fn a_dodge_that_came_too_late_is_the_first_press() {
    let dodge = Some(Name::new("dodge"));
    for (what, busy, presses, lasts) in [
        ("none", true, &[][..], 90),
        ("in the step of the catch", false, &[12], 75),
        ("in that step, and it waits", true, &[12], 75),
        ("before it, and it waits", true, &[10], 75),
        ("both", true, &[10, 12], 75),
        ("two that wait", true, &[9, 11], 75),
        ("one that waits, and one against the hold", true, &[10, 14], 60),
        ("the step after", false, &[13], 75),
    ] {
        let mut fight = Fight::new();
        assert!(fight.sim.press_intent(fight.foe, SEIZE));
        let (mut held, mut before) = (0, None);
        for step in 1..=130 {
            // A flinch takes a dodge from its 10th tick on, so a press that's made before then waits for that.
            if busy && step == 6 {
                assert!(fight.sim.force_move(fight.hero, Name::new("flinch")));
            }
            fight.step(if presses.contains(&step) { Buttons::DODGE } else { Buttons::NONE });
            let now = plays(&fight.sim, fight.hero);
            assert!(now != dodge || before == dodge || step == 12, "{what}, step {step}: one started");
            before = now;
            held += u32::from(holds(&fight.sim, fight.foe).is_some());
        }
        assert_eq!(held, lasts, "{what}");
    }

    // With nobody there to catch them, the one that waits does start.
    let mut fight = Fight::new();
    let mut dodged = false;
    for step in 1..=40 {
        if step == 6 {
            assert!(fight.sim.force_move(fight.hero, Name::new("flinch")));
        }
        fight.step(if step == 10 { Buttons::DODGE } else { Buttons::NONE });
        dodged |= plays(&fight.sim, fight.hero) == dodge;
    }
    assert!(dodged);

    // One that's been down since a dodge long over is no press, before the catch or after it.
    let mut fight = Fight::new();
    for _ in 0..40 {
        fight.step(Buttons::DODGE);
    }
    let hero = fight.hero;
    put(&mut fight.sim, hero, Vec3::ZERO);
    assert!(fight.sim.press_intent(fight.foe, SEIZE));
    let mut held = 0;
    for _ in 0..130 {
        fight.step(Buttons::DODGE);
        held += u32::from(holds(&fight.sim, fight.foe).is_some());
    }
    assert_eq!(held, 90);
}

/// A press that takes off more than there is ends it there, a late one as the hold begins: on its next step.
#[test]
fn a_press_that_takes_more_than_there_is_ends_it() {
    for (at, lasts) in [(12, 1), (20, 8)] {
        let mut fight = Fight::with(&moves(), GrabDocument { press: 1000, ..row() }, 1.0, |_| {});
        assert!(fight.sim.press_intent(fight.foe, SEIZE));
        let mut held = 0;
        for step in 1..=130 {
            fight.step(if step == at { Buttons::DODGE } else { Buttons::NONE });
            held += u32::from(holds(&fight.sim, fight.foe).is_some());
        }
        assert_eq!(held, lasts, "pressed on step {at}");
    }
}

/// A hand that reaches higher touches somebody over it too, but catches nobody over 1.4 m up.
#[test]
fn nobody_is_caught_far_above_or_below() {
    for (height, caught) in [(1.39, true), (1.41, false), (-1.39, true), (-1.41, false)] {
        let mut document = moves();
        for key in &mut the_move(&mut document, "seize").motion.paths[0].keys {
            key.offset[1] += height;
        }
        let mut fight = Fight::with(&document, row(), 1.0, |_| {});
        let hero = fight.hero;
        put(&mut fight.sim, hero, Vec3::Y * height);
        assert!(fight.sim.press_intent(fight.foe, SEIZE));
        let (mut touched, mut ever) = (0, false);
        for _ in 0..20 {
            fight.step(Buttons::NONE);
            touched += fight.sim.hits().events().len();
            ever |= holds(&fight.sim, fight.foe).is_some();
        }
        assert!(touched > 0, "{height}: it touched them");
        assert_eq!(ever, caught, "{height}");
    }
}

/// However a hold ends, nobody catches whoever it was, or whoever has swapped in for them, for 120 steps from then on,
/// and then anybody does. Only a teleport of theirs, which is how they go back to a checkpoint, starts it over.
#[test]
fn whoever_was_held_is_spared_and_so_is_their_party() {
    struct Over {
        what: &'static str,
        press: Buttons,
        act: fn(&mut Fight),
        /// What's done once it's over.
        then: fn(&mut Fight),
        change: fn(&mut MoveSetDocument),
        /// Whether the other member is on the field after it.
        swapped: bool,
        spared: u32,
    }
    let over = Over {
        what: "its time",
        press: Buttons::NONE,
        act: |_| {},
        then: |_| {},
        change: |_| {},
        swapped: false,
        spared: 120,
    };
    let ends = [
        Over { what: "a press", press: Buttons::DODGE, ..over },
        Over { what: "a swap", press: Buttons::SWAP, swapped: true, ..over },
        Over { what: "a heavy blow on them", act: |fight| fight.blow("heavy"), ..over },
        Over {
            what: "one that fells them",
            act: |fight| fight.blow("light"),
            change: |m| {
                m.fighter.as_mut().unwrap().health = 1;
                // The other comes in once they've fallen, which takes 120 ticks as it's written.
                the_move(m, "defeat").recovery = 10;
            },
            swapped: true,
            ..over
        },
        Over { what: "the holder is gone", act: |fight| assert!(fight.sim.despawn(fight.foe)), ..over },
        Over {
            what: "they are gone",
            act: |fight| assert!(fight.sim.despawn(fight.hero)),
            swapped: true,
            ..over
        },
        Over { what: "it was let go of", act: |fight| assert!(fight.sim.release(fight.foe)), ..over },
        Over {
            what: "a teleport of who held",
            act: |fight| {
                let place = crate::Place { position: Vec3::Z * 9.0, yaw: 0.0 };
                fight.sim.teleport(fight.foe, place).unwrap();
            },
            ..over
        },
        Over {
            what: "one of theirs",
            act: |fight| {
                let place = crate::Place { position: Vec3::ZERO, yaw: 0.0 };
                fight.sim.teleport(fight.hero, place).unwrap();
            },
            spared: 0,
            ..over
        },
        Over {
            what: "one of whoever has come in for them",
            press: Buttons::SWAP,
            act: |_| {},
            then: |fight| {
                let second = fight.sim.party().active().unwrap();
                fight.sim.teleport(second, crate::Place { position: Vec3::ZERO, yaw: 0.0 }).unwrap();
            },
            swapped: true,
            spared: 0,
            ..over
        },
        over,
    ];
    for Over { what, press, act, then, change, swapped, spared } in ends {
        // How long after it ended the other one's hand touches them, which is on the 12th step of its move.
        for (after, caught) in [(spared.max(41) - 1, spared == 0), (spared.max(41), true)] {
            let mut fight = Fight::with(&moves(), row(), 1.0, change);
            fight.catch();
            act(&mut fight);
            let mut ended = None;
            for step in 1..=300 {
                fight.step(if step % 2 == 1 && ended.is_none() { press } else { Buttons::NONE });
                let held = fight.sim.actor(fight.foe).is_some_and(|foe| foe.seizes.is_some());
                let Some(ended) = ended else {
                    ended = (!held).then_some(step);
                    if !held {
                        then(&mut fight);
                    }
                    continue;
                };
                let active = fight.sim.party().active().unwrap();
                // Wherever a blow has sent them.
                put(&mut fight.sim, active, Vec3::ZERO);
                if step == ended + after - 12 {
                    fight.blow("seize");
                }
                assert!(step < ended + after || (active == fight.hero) != swapped, "{what}");
                let has = holds(&fight.sim, fight.ally) == Some(active);
                assert_eq!(
                    has,
                    caught && (ended + after..ended + after + 90).contains(&step),
                    "{what}: {step}"
                );
            }
        }
    }
}

/// Nobody is spared for somebody who isn't of their party, and whoever is gone for good is forgotten.
#[test]
fn only_their_own_party_is_spared() {
    let mut sim = Simulation::new(SimConfig::default());
    let set = add(&mut sim, &moves(), row());
    let mut spawn = |position: Vec3, yaw, side| {
        let faction = Faction::new(side).unwrap();
        sim.spawn(ActorSpawn { position, yaw, moves: Some(set), faction, ..ActorSpawn::default() }).unwrap()
    };
    let [one, other] = [0.0, 9.0].map(|x| spawn(Vec3::X * x, 0.0, 1));
    let [foe, next] = [0.0, 9.0].map(|x| spawn(Vec3::new(x, 0.0, 1.0), std::f32::consts::PI, 2));
    let spared = |sim: &Simulation| {
        let spared = &sim.world().resource::<Grabs>().spared;
        spared.iter().map(|&(id, _)| id).collect::<Vec<_>>()
    };
    // What a rule didn't begin spares nobody, whatever it's called.
    assert!(sim.seize(foe, one, SEIZE));
    sim.step(&TickActions::NEUTRAL);
    assert!(sim.release(foe) && spared(&sim).is_empty());
    // The later of the two comes first, and they're kept in order all the same.
    for (holder, whom) in [(next, other), (foe, one)] {
        assert!(sim.press_intent(holder, SEIZE));
        for _ in 0..12 {
            sim.step(&TickActions::NEUTRAL);
        }
        assert_eq!(holds(&sim, holder), Some(whom));
        assert!(sim.release(holder));
    }
    assert_eq!(spared(&sim), [one, other]);
    assert!(sim.despawn(one));
    sim.step(&TickActions::NEUTRAL);
    assert_eq!(spared(&sim), [other]);
}

/// Two who swing whenever they can, at any time to each other, have somebody for less than half the time, and for less
/// if they press dodge.
#[test]
fn two_who_take_turns_dont_have_somebody_for_good() {
    for (every, most) in [(None, 560), (Some(6), 300)] {
        for wait in (0..=90).step_by(9) {
            let mut sim = Simulation::new(SimConfig::default());
            let set = add(&mut sim, &moves(), row());
            let mut spawn = |z: f32, side| {
                let (position, yaw) = (Vec3::Z * z, facing(z));
                let faction = Faction::new(side).unwrap();
                let moves = Some(set);
                sim.spawn(ActorSpawn { position, yaw, moves, faction, ..ActorSpawn::default() }).unwrap()
            };
            let (hero, foes) = (spawn(0.0, 1), [spawn(1.0, 2), spawn(-1.0, 2)]);
            let (mut held, mut since, mut free) = (0, 0, 200);
            for step in 0..1200 {
                for (index, &foe) in foes.iter().enumerate() {
                    if step >= wait * index && plays(&sim, foe).is_none() {
                        sim.press_intent(foe, SEIZE);
                    }
                }
                // As soon as somebody can: 12 steps after they're caught.
                let presses = every.is_some_and(|every| since >= 12 && (since - 12) % every == 0);
                let buttons = if presses { Buttons::DODGE } else { Buttons::NONE };
                sim.step(&pressing(hero, buttons, Stick::CENTER));
                if foes.iter().any(|&foe| holds(&sim, foe) == Some(hero)) {
                    assert!(since > 0 || free >= 120, "{every:?}, {wait}: caught again after {free} steps");
                    (held, since, free) = (held + 1, since + 1, 0);
                } else {
                    (since, free) = (0, free + 1);
                }
            }
            assert!((100..most).contains(&held), "{every:?}, {wait}: {held}");
        }
    }
}

/// On the ground with a controller: whoever is held goes nowhere by a bit, with the stick, by jumping or in their own
/// blows, and does all of it again as soon as they're free. Buttons that are still down then aren't new presses.
#[test]
fn whoever_is_held_stays_where_they_are_and_then_goes_on_at_once() {
    let floor = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(50.0, 0.5, 50.0) }),
        pose: Pose::at(Vec3::Y * -0.5),
        memberships: Group::World.mask(),
    };
    let run = |caught: bool, buttons: fn(u32) -> Buttons| {
        let mut sim = Simulation::new(SimConfig::default());
        sim.set_physics_world(PhysicsWorld::new(vec![floor.clone()], sim.body_capacity()).unwrap()).unwrap();
        let controller = Some(sim.add_controller_profile(&ControllerProfile::default()).unwrap());
        let hero_moves = Some(sim.add_move_set(fixtures::slice().compile().unwrap()));
        let foe_moves = Some(add(&mut sim, &moves(), row()));
        let mut spawn = |moves, z: f32, side| {
            let (position, yaw, faction) = (Vec3::Z * z, facing(z), Faction::new(side).unwrap());
            sim.spawn(ActorSpawn { position, yaw, moves, controller, faction }).unwrap()
        };
        let (hero, foe) = (spawn(hero_moves, 0.0, 1), spawn(foe_moves, 1.0, 2));
        // Each comes down onto the floor first.
        for _ in 0..10 {
            sim.step(&TickActions::NEUTRAL);
        }
        if caught {
            assert!(sim.press_intent(foe, SEIZE));
        }
        for _ in 0..12 {
            sim.step(&TickActions::NEUTRAL);
        }
        assert_eq!(holds(&sim, foe).is_some(), caught);
        let mut trail = vec![(view(&sim, hero), plays(&sim, hero), caught)];
        for step in 1..=110 {
            sim.step(&pressing(hero, buttons(step), Stick::from_axes(-1.0, 0.0)));
            trail.push((view(&sim, hero), plays(&sim, hero), holds(&sim, foe).is_some()));
        }
        trail
    };
    let bits = |view: &ActorView| (view.position.to_array().map(f32::to_bits), view.yaw.to_bits());

    // The stick alone, and then jump and dodge held down with it from the 20th step on.
    for (buttons, over) in [
        ((|_| Buttons::NONE) as fn(u32) -> Buttons, 90),
        (|step| if step >= 20 { Buttons::JUMP.union(Buttons::DODGE) } else { Buttons::NONE }, 75),
    ] {
        let trail = run(true, buttons);
        let at = bits(&trail[0].0);
        for (step, (now, name, held)) in trail.iter().enumerate() {
            assert_eq!(*held, step < over, "step {step}");
            assert_eq!(*name, None, "step {step}: nothing starts, then or once they're free");
            assert!(step > over || bits(now) == at, "step {step}: {:?}", now.position);
            assert!(step <= over || now.position.x < trail[step - 1].0.position.x, "step {step}: they walk");
            assert!(now.position.y.abs() < 0.05, "step {step}: and they're on the ground");
        }
        let free = run(false, |_| Buttons::NONE);
        assert!(free[1].0.position.x < free[0].0.position.x, "as anybody does on their first step");
    }

    // Two blows that would carry them on, each of which still plays. The third of the string would free them.
    let blows: fn(u32) -> Buttons =
        |step| if [5, 18].contains(&step) { Buttons::LIGHT } else { Buttons::NONE };
    let trail = run(true, blows);
    let went = |trail: &[(ActorView, Option<Name>, bool)], step: usize| {
        let apart = trail[step].0.position - trail[0].0.position;
        (apart.x, apart.z)
    };
    assert_eq!([trail[10].1, trail[25].1], [Some(Name::new("light_1")), Some(Name::new("light_2"))]);
    assert!(trail[..60].iter().all(|(_, _, held)| *held));
    assert_eq!(went(&trail, 59), (0.0, 0.0), "held");
    assert!(went(&run(false, blows), 59).1 > 0.2, "and as it would have been");
}

/// A blow's push takes whoever is held along, and far enough takes them out of it.
#[test]
fn a_blow_pushes_whoever_is_held() {
    let far: fn(&mut MoveSetDocument) = |m| {
        let attack = the_move(m, "light_1").hitboxes[0].attack.as_mut().unwrap();
        attack.knockback = sapphire_moves::Knockback { distance: 2.0, ..attack.knockback };
    };
    for (change, out) in [((|_| {}) as fn(&mut MoveSetDocument), false), (far, true)] {
        let mut document = moves();
        change(&mut document);
        let mut fight = Fight::with(&document, row(), 1.0, |_| {});
        fight.catch();
        fight.blow("light");
        let mut apart: f32 = 1.0;
        for step in 1..=40 {
            let was = apart;
            fight.step(Buttons::NONE);
            let to = view(&fight.sim, fight.hero).position - view(&fight.sim, fight.foe).position;
            apart = (to.x * to.x + to.z * to.z).sqrt();
            let held = holds(&fight.sim, fight.foe).is_some();
            assert_eq!(held, apart <= 1.4, "step {step}: {was} m, then {apart}");
        }
        assert!(apart > 1.0, "it pushed them");
        assert_eq!(apart > 1.4, out);
    }
}

/// An encounter's one token stays with the enemy who holds somebody, through all three moves: the other waits, as eager
/// as it is, and the one who held rests as after an attack.
#[test]
fn nobody_else_attacks_while_one_holds() {
    let zone = ZoneDocument::from_ron(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (
            grid: (cell_size: 16.0),
            spawners: [
                (name: "a", position: (0.0, 0.0, 1.0), yaw_degrees: 180.0, spawns: "slice"),
                (name: "b", position: (0.0, 0.0, -1.0), yaw_degrees: 0.0, spawns: "slice"),
            ],
            triggers: [(name: "start", position: (0.0, 0.0, 0.0), volume: Sphere(radius: 2.0), event: "entered")],
            encounters: ["8e62f1d9-b3c7-4a58-a14e-37c90d5fb186"],
        ))"#,
    );
    let zone = zone.unwrap().cook(ZoneGeometry::default()).unwrap().to_cooked().unwrap();
    let encounter = EncounterDocument::from_ron(
        r#"(type: "sapphire::zone::EncounterDocument", version: 1, data: (
            starts_on: "entered", faction: 2, tokens: 1, token_rest: 0,
            waves: [(when: Start, gap: 0, spawners: ["a", "b"])],
        ))"#,
    );
    let encounter = encounter.unwrap().cook().unwrap().to_cooked().unwrap();
    let mut sim = Simulation::new(SimConfig::default());
    let document = moves();
    let set = add(&mut sim, &document, row());
    let mut kind = fixtures::enemy();
    for brain in kind.brains.values_mut() {
        brain.patience = sapphire_moves::TickRange { min: 1, max: 2 };
        // Apart from what a reaction takes, so that the two are told apart by how long it stands.
        brain.rest = sapphire_moves::TickRange { min: 50, max: 60 };
        brain.recover = sapphire_moves::TickRange { min: 1, max: 2 };
        brain.rise = None;
        brain.attacks[0].intent = "seize".to_owned();
    }
    sim.add_enemy(set, kind.compile(&document).unwrap().mind).unwrap();
    let hero = ActorSpawn { moves: Some(set), faction: Faction::new(1).unwrap(), ..ActorSpawn::default() };
    let hero = sim.spawn(hero).unwrap();
    // Whom a trigger watches.
    sim.give_soft_lock(hero);
    let cast = ZoneCast { moves: &[("slice", set)], controller: None };
    sim.set_zone(Zone::read(&zone).unwrap(), cast, |_| Some(&encounter)).unwrap();

    let mut held = 0;
    let mut let_go = 0;
    let mut rested = 0;
    let mut was = None;
    for step in 0..900 {
        sim.step(&TickActions::NEUTRAL);
        let foes: Vec<_> = sim.actors().filter(|actor| actor.id != hero).collect();
        let attacking = foes.iter().filter(|foe| foe.brain.is_attacking()).count();
        assert!(attacking <= 1, "step {step}");
        for foe in &foes {
            let now = plays(&sim, foe.id);
            if foe.seizes.is_some() || now == Some(HOLD) || now == Some(LOST) {
                assert!(foe.brain.is_attacking(), "step {step}: {:?} in {now:?}", foe.brain.state());
                assert_eq!(sim.zone().unwrap().encounters()[0].tokens_held(), 1, "step {step}");
                held += u32::from(foe.seizes.is_some());
                let_go += u32::from(now == Some(LOST));
                was = Some(foe.id);
            } else if was == Some(foe.id) && !foe.brain.is_attacking() {
                was = None;
                let BrainState::Resting { until } = foe.brain.state() else {
                    panic!("step {step}: {:?}", foe.brain.state())
                };
                assert!(until.since(foe.clock_now).whole_ticks() >= 45, "step {step}: an attack's rest");
                rested += 1;
            }
        }
    }
    // `seize_lost` is 40 ticks long.
    assert!(held >= 180 && let_go >= 80 && rested >= 2, "{held}, {let_go}, {rested}");
}

/// The rows a set has are in the hash of what a run depends on, each field of them, and none are as if there were no
/// such thing. A set without a row's moves is refused them, and a restart leaves them where they are.
#[test]
fn what_catches_is_in_the_tables_a_run_depends_on() {
    type Flip = fn(&mut GrabDef);
    let flips: [Flip; 8] = [
        |def| def.catches = Name::new("light_1"),
        |def| def.holds = Name::new("dazed"),
        |def| def.lets_go = Name::new("flinch"),
        |def| def.ticks += 1,
        |def| def.reach = 1.0,
        |def| def.past = 1.5,
        |def| def.press += 1,
        |def| def.spares += 1,
    ];
    let document = moves();
    let [def] = compiled(&document, row())[..] else { panic!("one row") };
    let mut sim = Simulation::new(SimConfig::default());
    let sets = [(); 2].map(|()| sim.add_move_set(document.compile().unwrap()));
    let without = sim.tables_hash();
    sim.set_grabs(sets[0], Vec::new()).unwrap();
    assert_eq!(sim.tables_hash(), without, "none written is none there");
    let mut hashes = vec![without];
    for (set, rows) in
        [(sets[0], vec![def]), (sets[0], vec![def, def]), (sets[0], vec![]), (sets[1], vec![def])]
    {
        let none = rows.is_empty();
        sim.set_grabs(set, rows).unwrap();
        if !none {
            hashes.push(sim.tables_hash());
        }
    }
    for flip in flips {
        let mut other = def;
        flip(&mut other);
        sim.set_grabs(sets[1], vec![other]).unwrap();
        hashes.push(sim.tables_hash());
    }
    for (index, hash) in hashes.iter().enumerate() {
        assert!(!hashes[index + 1..].contains(hash), "{index} of {hashes:?}");
    }

    let last = sim.tables_hash();
    sim.ecs_mut().world_mut().resource_mut::<MoveLibrary>().restart();
    assert_eq!(sim.tables_hash(), last, "a restart keeps them");
    sim.set_grabs(sets[1], Vec::new()).unwrap();
    assert_eq!(sim.tables_hash(), without);

    let bare = sim.add_move_set(fixtures::slice().compile().unwrap());
    let error = sim.set_grabs(bare, vec![def]).unwrap_err().to_string();
    assert!(error.contains("seize"), "{error}");
    assert!(sim.set_grabs(MoveSetId::from_raw(9), vec![def]).is_err());
}

/// A catch goes by where the foe faces, whichever way that is, and only a hitbox without an attack makes one.
#[test]
fn what_catches_is_in_front_and_has_no_attack() {
    let plain: fn(&mut MoveSetDocument) = |_| {};
    // The hand passes her by, and a blow beside it finds her.
    let blow: fn(&mut MoveSetDocument) = |m| {
        let attack = the_move(m, "light_1").hitboxes[0].attack.clone();
        let seize = the_move(m, "seize");
        let mut far = seize.motion.paths[0].clone();
        far.name = "far".to_owned();
        for key in &mut far.keys {
            key.offset[1] += 20.0;
        }
        seize.motion.paths.push(far);
        let hand = seize.hitboxes[0].clone();
        seize.hitboxes[0].path = "far".to_owned();
        seize.hitboxes.push(sapphire_moves::HitboxDocument { name: "blow".to_owned(), attack, ..hand });
    };
    let back: fn(&mut MoveSetDocument) = |m| {
        for key in &mut the_move(m, "seize").motion.paths[0].keys {
            key.offset[2] = -key.offset[2];
        }
    };
    let quarter = std::f32::consts::FRAC_PI_2;
    for (what, foes, yaw, away, caught) in [
        ("to its left", plain, quarter, Vec3::X, true),
        ("to its right", plain, -quarter, Vec3::NEG_X, true),
        ("behind it, by a hand that goes back", back, quarter, Vec3::NEG_X, false),
        ("a blow", blow, quarter, Vec3::X, false),
    ] {
        let mut document = moves();
        foes(&mut document);
        let mut fight = Fight::with(&document, row(), 1.0, |_| {});
        let Fight { hero, foe, .. } = fight;
        let at = entity(&fight.sim, foe);
        *fight.sim.ecs_mut().world_mut().get_mut::<ActorTransform>(at).unwrap() =
            ActorTransform { position: Vec3::ZERO, yaw };
        put(&mut fight.sim, hero, away);
        assert!(fight.sim.press_intent(foe, SEIZE));
        let (mut touched, mut ever) = (0, false);
        for _ in 0..40 {
            fight.step(Buttons::NONE);
            touched += fight.sim.hits().events().len();
            ever |= holds(&fight.sim, foe).is_some();
        }
        assert!(touched > 0, "{what}: it touched them");
        assert_eq!(ever, caught, "{what}");
    }
}

/// A heavy blow that lands in the very step of the touch has sent them off: they aren't caught.
#[test]
fn nobody_is_caught_in_the_step_of_a_blow_that_would_free_them() {
    let mut together = 0;
    for wait in 0..8 {
        let mut fight = Fight::new();
        fight.blow("heavy");
        let (mut blow, mut touch, mut ever) = (None, None, None);
        for step in 0..40 {
            if step == wait {
                assert!(fight.sim.press_intent(fight.foe, SEIZE));
            }
            let before = fight.sim.stats().hits_applied;
            fight.step(Buttons::NONE);
            let foe = fight.foe;
            if fight.sim.stats().hits_applied > before {
                blow = Some(step);
            }
            if fight.sim.hits().events().iter().any(|event| event.attacker == foe) {
                touch = Some(step);
            }
            if holds(&fight.sim, foe).is_some() {
                ever = ever.or(Some(step));
            }
        }
        if touch.is_some() && touch == blow {
            together += 1;
            assert_eq!(ever, None, "{wait}: both in step {touch:?}");
        }
    }
    assert!(together > 0, "they met in a step");
}

/// What waits for a window as they're caught, or is pressed after: an attack plays, and a jump that a set has a move for
/// doesn't.
#[test]
fn whoever_is_held_keeps_their_attacks_and_loses_their_jumps() {
    for (button, name, plays_it) in [(Buttons::LIGHT, "light_1", true), (Buttons::JUMP, "heavy", false)] {
        for at in [11, 14] {
            let mut fight = Fight::with(&moves(), row(), 1.0, |m| {
                let hop = sapphire_moves::IntentDocument {
                    name: "hop".to_owned(),
                    button: Some(sapphire_moves::Button::Jump),
                    ..m.intents[0].clone()
                };
                let allow = sapphire_moves::AllowDocument {
                    intent: "hop".to_owned(),
                    target: "heavy".to_owned(),
                    ..m.neutral[0].clone()
                };
                m.intents.push(hop);
                m.neutral.push(allow);
            });
            assert!(fight.sim.press_intent(fight.foe, SEIZE));
            let mut ever = false;
            for step in 1..=40 {
                // A flinch that ends on the 19th step: a press of light lasts 12 ticks.
                if step == 3 {
                    assert!(fight.sim.force_move(fight.hero, Name::new("flinch")));
                }
                fight.step(if step == at { button } else { Buttons::NONE });
                ever |= plays(&fight.sim, fight.hero) == Some(Name::new(name));
                let seizes = view(&fight.sim, fight.foe).seizes;
                assert_eq!(seizes.is_some(), step >= 12, "step {step}");
                let whole = seizes.is_none_or(|seizes| seizes.until == Some(seizes.since + 90));
                assert!(whole, "step {step}: {name} is no press against the hold");
            }
            assert_eq!(ever, plays_it, "{name}, pressed on step {at}");
        }
    }
}

/// A medium blow on whoever is held pushes them, and leaves them held.
#[test]
fn a_medium_blow_tears_nobody_loose() {
    let mut fight = Fight::caught();
    put(&mut fight.sim, fight.ally, Vec3::X * 0.9);
    assert!(fight.sim.force_move(fight.ally, Name::new("light_3")));
    let before = fight.sim.stats().hits_applied;
    for _ in 0..40 {
        fight.step(Buttons::NONE);
        assert_eq!(holds(&fight.sim, fight.foe), Some(fight.hero));
    }
    assert_eq!(fight.sim.stats().hits_applied, before + 1);
}

/// A hold's time is in steps, whatever the world's own speed.
#[test]
fn slow_motion_makes_no_hold_longer() {
    let mut fight = Fight::caught();
    let mut clock = fight.sim.ecs_mut().world_mut().resource_mut::<WorldClock>();
    clock.0.push_scale(ScaleSource::Gameplay, 500).unwrap();
    for step in 1..=90 {
        fight.step(Buttons::NONE);
        assert_eq!(holds(&fight.sim, fight.foe).is_some(), step < 90, "step {step}");
    }
}

/// A kind with two moves that catch goes on by the row of the one that did.
#[test]
fn the_second_row_of_two_goes_by_its_own_numbers() {
    let mut foes = moves();
    for (name, other) in [("seize", "grip"), ("seize_hold", "grip_hold")] {
        let mut copy = the_move(&mut foes, name).clone();
        copy.name = other.to_owned();
        foes.moves.push(copy);
    }
    let first = GrabDocument {
        catches: "grip".to_owned(),
        holds: "grip_hold".to_owned(),
        ticks: 30,
        spares: 7,
        ..row()
    };
    let mut kind = fixtures::enemy();
    kind.grabs = vec![first, row()];
    let rows = kind.compile_grabs(&foes).unwrap();
    let mut fight = Fight::with(&foes, row(), 1.0, |_| {});
    fight.sim.set_grabs(fight.set, rows).unwrap();
    fight.catch();
    for step in 1..=90 {
        fight.step(Buttons::NONE);
        assert_eq!(holds(&fight.sim, fight.foe).is_some(), step < 90, "step {step}");
    }
    let spared = |fight: &Fight| !fight.sim.world().resource::<Grabs>().spared.is_empty();
    // A live edit takes the rows away, and whoever is spared is forgotten in their time all the same.
    fight.sim.set_grabs(fight.set, Vec::new()).unwrap();
    for step in 1..=130 {
        fight.step(Buttons::NONE);
        assert_eq!(spared(&fight), step < 120, "step {step}");
    }
}
