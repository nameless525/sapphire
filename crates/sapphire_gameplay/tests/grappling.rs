//! Grappling (M6 A18), on the heroine's moves and numbers and a zone of anchors, one case a test: a press of jump
//! in the air grapples the nearest anchor in reach and in sight, its move pulling her to hang under it and swinging
//! her on past, to let go at the swing's top and land; an anchor out of reach, behind a wall, on its far side of a
//! cone, below her hands or behind her is refused, and the press goes on to a glide's; a hidden nearer anchor gives
//! way to a farther one in sight; on the ground a press jumps; a press while a move runs grapples nothing; a glide's
//! press grapples before it drops; a defeat ends the swing; a party won't swap her out of it. Each case says what
//! its press cast: an anchor weighed by distance and angles alone costs nothing, and those that pass one ray each,
//! nearest first, until one is in sight or `GRAPPLE_RAYS` are spent.

use sapphire_core::Name;
use sapphire_gameplay::traversal::{GRAPPLE_HANG, GRAPPLE_RAYS};
use sapphire_gameplay::{
    ActorActions, ActorId, ActorSpawn, Buttons, GroundMode, PartyTuning, SimConfig, Simulation, Stick,
    TickActions, TraversalMode, ZoneCast, replay,
};
use sapphire_math::Vec3;
use sapphire_moves::MoveSet;
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_zone::{Zone, ZoneDocument, ZoneGeometry};

use std::f32::consts::PI;

/// Her grapple's length: the pull's ticks, then the swing's, then the move's end.
const PULL: u32 = 18;
const LENGTH: u32 = 40;
/// Where the swing's table leaves her, past the hang: forward and up, in metres (`tools/motion/frames.py`).
const SWING: (f32, f32) = (1.455, 0.679);

fn floor() -> StaticCollider {
    block(0, Vec3::new(0.0, -0.5, 0.0), Vec3::new(200.0, 0.5, 200.0))
}

fn block(id: u32, center: Vec3, half_extents: Vec3) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents }),
        pose: Pose::at(center),
        memberships: Group::World.mask(),
    }
}

/// A zone holding `anchors`, a document's list, and nothing else, cooked.
fn zone_of(anchors: &str) -> AlignedVec {
    let text = format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), anchors: [{anchors}]))"#
    );
    let document = ZoneDocument::from_ron(&text).expect("a good zone");
    document.cook(ZoneGeometry::default()).expect("cooks").to_cooked().expect("archives")
}

/// One anchor named `name` at `at` with `reach`, and `more` of its fields.
fn anchor(name: &str, at: Vec3, reach: f32, more: &str) -> String {
    format!(r#"(name: "{name}", position: ({:?}, {:?}, {:?}), reach: {reach:?}{more})"#, at.x, at.y, at.z)
}

/// A simulation on `statics` and a zone of `anchors`, with `count` heroines on `set` spawned at `at` facing +Z
/// (a spawn over the floor falls), as a party if there's more than one.
fn grapplers(
    statics: Vec<StaticCollider>,
    anchors: &str,
    set: MoveSet,
    at: Vec3,
    count: usize,
) -> (Simulation, Vec<ActorId>) {
    let mut sim = Simulation::new(SimConfig { max_actors: 8, ..SimConfig::default() });
    sim.set_physics_world(PhysicsWorld::new(statics, sim.body_capacity()).unwrap()).unwrap();
    let zone = zone_of(anchors);
    sim.set_zone(Zone::read(&zone).expect("reads"), ZoneCast { moves: &[], controller: None }, |_| None)
        .unwrap();
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let actors: Vec<ActorId> = (0..count)
        .map(|_| {
            sim.spawn(ActorSpawn { position: at, yaw: 0.0, moves, controller, ..ActorSpawn::default() })
                .unwrap()
        })
        .collect();
    if count > 1 {
        sim.form_party(&actors, PartyTuning { swap_cooldown: 10, rest: 10 }).unwrap();
    }
    (sim, actors)
}

/// One heroine on her own moves, over the floor at `height`, and a zone of `anchors`.
fn heroine(height: f32, anchors: &str) -> (Simulation, ActorId) {
    heroine_among(vec![floor()], height, anchors)
}

fn heroine_among(statics: Vec<StaticCollider>, height: f32, anchors: &str) -> (Simulation, ActorId) {
    let (sim, actors) =
        grapplers(statics, anchors, replay::player_moves().unwrap(), Vec3::new(0.0, height, 0.0), 1);
    (sim, actors[0])
}

fn act(actor: ActorId, buttons: Buttons) -> TickActions {
    let mut actions = TickActions::NEUTRAL;
    actions.set(actor, ActorActions { buttons, stick: Stick::CENTER }).unwrap();
    actions
}

fn feet(sim: &Simulation, actor: ActorId) -> Vec3 {
    sim.actor(actor).unwrap().position
}

/// The move she's playing, by name, and how many whole ticks into it.
fn playing(sim: &Simulation, actor: ActorId) -> Option<(Name, u64)> {
    let current = sim.actor(actor).unwrap().moves.current?;
    Some((current.name, current.tick()))
}

fn grappling(sim: &Simulation, actor: ActorId) -> bool {
    playing(sim, actor).is_some_and(|(name, _)| name == Name::new("grapple"))
}

/// Falls for `ticks`, then presses jump, and says what the press cast for a grapple.
fn press_after(sim: &mut Simulation, actor: ActorId, ticks: u32) -> u64 {
    for _ in 0..ticks {
        sim.step(&TickActions::NEUTRAL);
    }
    let before = sim.stats().grapple_casts;
    sim.step(&act(actor, Buttons::JUMP));
    sim.stats().grapple_casts - before
}

/// Steps until her grapple has run `tick` whole ticks, at most a move's length.
fn run_to(sim: &mut Simulation, actor: ActorId, tick: u64) {
    for _ in 0..=LENGTH {
        if playing(sim, actor).is_some_and(|(name, at)| name == Name::new("grapple") && at >= tick) {
            return;
        }
        sim.step(&TickActions::NEUTRAL);
    }
    panic!("her grapple never reached tick {tick}: {:?}", playing(sim, actor));
}

/// The gap's anchor, 4 m ahead and 6 m up, reached from 8 m.
const GAP: Vec3 = Vec3::new(0.0, 6.0, 4.0);

fn gap() -> String {
    anchor("gap", GAP, 8.0, "")
}

#[test]
fn a_running_grapple_keeps_its_original_anchor_across_a_reload() {
    let (mut sim, actor) = heroine(3.0, &gap());
    press_after(&mut sim, actor, 3);
    let before = sim.actor(actor).unwrap().moves.current.unwrap();
    let aim = before.aim.unwrap();
    assert!(aim.hold.unwrap().distance(GAP) < 0.001);
    let edited = include_str!("../../../content/combat/player/player.moves.ron")
        .replace("grapple_hang: 1.9", "grapple_hang: 1.5");
    let updated = replay::compile_document(&edited, Some(&replay::player_moves().unwrap())).unwrap();
    assert_eq!(updated.set.traversal().unwrap().grapple_hang, 1.5);
    sim.tune_move_set(before.at.set, updated.set).unwrap();
    run_to(&mut sim, actor, 4);
    let after = sim.actor(actor).unwrap().moves.current.unwrap();
    assert_eq!(after.at, before.at);
    assert_eq!(after.aim.unwrap(), aim);
}

/// A press in a fall with the gap's anchor in reach grapples it, by one ray: the pull brings her feet to hang
/// [`GRAPPLE_HANG`] under it by the end of its window, and no glide opened.
#[test]
fn a_press_in_the_air_grapples_an_anchor_in_reach() {
    let (mut sim, actor) = heroine(3.0, &gap());
    assert_eq!(press_after(&mut sim, actor, 3), 1, "one ray to the anchor");
    let stats = sim.stats();
    assert_eq!(
        (stats.grapples_started, stats.grapples_refused, stats.glides_started),
        (1, 0, 0),
        "{stats:?}"
    );
    run_to(&mut sim, actor, u64::from(PULL));
    let hang = GAP - Vec3::Y * GRAPPLE_HANG;
    let at = feet(&sim, actor);
    assert!((at - hang).length() < 0.05, "she hangs under the anchor: {at}, not {hang}");
    assert_eq!(
        sim.actor(actor).unwrap().controller.state.traversal,
        TraversalMode::None,
        "a move, not a mode"
    );
}

/// The swing carries her on past the anchor, the table's arc, and lets go at its top: no move runs and she falls,
/// from where the swing left her.
#[test]
fn the_swing_carries_her_past_the_anchor_and_lets_go() {
    let (mut sim, actor) = heroine(3.0, &gap());
    press_after(&mut sim, actor, 3);
    run_to(&mut sim, actor, u64::from(LENGTH - 1));
    sim.step(&TickActions::NEUTRAL);
    assert!(!grappling(&sim, actor), "the swing let go: {:?}", playing(&sim, actor));
    let hang = GAP - Vec3::Y * GRAPPLE_HANG;
    let released = feet(&sim, actor);
    let past = released - hang;
    assert!((past.z - SWING.0).abs() < 0.1 && past.x.abs() < 0.01, "past the anchor: {past}");
    assert!((past.y - SWING.1).abs() < 0.1, "at the swing's top: {past}");
    for _ in 0..10 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert!(feet(&sim, actor).y < released.y, "falling from the release");
    assert_eq!(sim.actor(actor).unwrap().controller.state.mode, GroundMode::Airborne);
}

/// From the swing's release she lands on the floor out into walking, the grapple's only move started.
#[test]
fn she_lands_out_of_a_swing() {
    let (mut sim, actor) = heroine(3.0, &gap());
    press_after(&mut sim, actor, 3);
    let started = sim.actor(actor).unwrap().moves.started;
    for _ in 0..200 {
        sim.step(&TickActions::NEUTRAL);
    }
    let view = sim.actor(actor).unwrap();
    assert_eq!(view.controller.state.mode, GroundMode::Grounded, "landed at {}", view.position);
    assert!(view.position.y.abs() < 0.01 && view.position.z > GAP.z, "past the gap: {}", view.position);
    assert!(view.moves.current.is_none());
    assert_eq!(view.moves.started, started, "no move after the grapple");
}

/// An anchor further than its reach from her hands is refused before any cast, and the press goes on to a glide's
/// ray, which finds the floor too near.
#[test]
fn an_anchor_out_of_reach_is_refused() {
    let (mut sim, actor) = heroine(3.0, &anchor("far", Vec3::new(0.0, 6.0, 12.0), 8.0, ""));
    assert_eq!(press_after(&mut sim, actor, 3), 0, "weighed by distance alone");
    let stats = sim.stats();
    assert_eq!((stats.grapples_started, stats.grapples_refused), (0, 1), "{stats:?}");
    assert_eq!((stats.glide_casts, stats.glides_started), (1, 0), "the glide's press, too low: {stats:?}");
    assert!(!grappling(&sim, actor));
}

/// A nearer anchor behind a wall doesn't hide a farther one in sight: the press casts toward each, nearest first, and
/// grapples the first its ray reaches.
#[test]
fn a_hidden_nearer_anchor_gives_way_to_one_in_sight() {
    let wall = block(1, Vec3::new(0.0, 5.0, 2.0), Vec3::new(3.0, 3.0, 0.2));
    let anchors = format!("{}, {}", gap(), anchor("aside", Vec3::new(-4.5, 6.0, 2.5), 8.0, ""));
    let (mut sim, actor) = heroine_among(vec![floor(), wall], 3.0, &anchors);
    assert_eq!(press_after(&mut sim, actor, 3), 2, "the gap's ray met the wall, the next reached aside");
    let stats = sim.stats();
    assert_eq!((stats.grapples_started, stats.grapples_refused), (1, 0), "{stats:?}");
    sim.step(&TickActions::NEUTRAL);
    run_to(&mut sim, actor, u64::from(PULL));
    let at = feet(&sim, actor);
    let under = Vec3::new(-4.5, 6.0, 2.5) - Vec3::Y * GRAPPLE_HANG;
    assert!((at - under).length() < 0.05, "under the one in sight: {at}");
}

/// Of four anchors in reach, all hidden, a press casts toward the nearest [`GRAPPLE_RAYS`] and no more.
#[test]
fn a_press_casts_at_most_its_rays() {
    let wall = block(1, Vec3::new(0.0, 5.0, 2.0), Vec3::new(6.0, 3.0, 0.2));
    let anchors = [0.0f32, 0.5, 1.0, 1.5]
        .map(|x| anchor(&format!("hidden_{}", (x * 2.0) as u32), Vec3::new(x, 6.0, 4.0), 8.0, ""))
        .join(", ");
    let (mut sim, actor) = heroine_among(vec![floor(), wall], 3.0, &anchors);
    assert_eq!(press_after(&mut sim, actor, 3), GRAPPLE_RAYS as u64);
    let stats = sim.stats();
    assert_eq!((stats.grapples_started, stats.grapples_refused), (0, 1), "{stats:?}");
}

/// An anchor behind a wall is refused by its one ray.
#[test]
fn an_anchor_out_of_sight_is_refused() {
    let wall = block(1, Vec3::new(0.0, 5.0, 2.0), Vec3::new(3.0, 3.0, 0.2));
    let (mut sim, actor) = heroine_among(vec![floor(), wall], 3.0, &gap());
    assert_eq!(press_after(&mut sim, actor, 3), 1, "one ray, which met the wall");
    let stats = sim.stats();
    assert_eq!((stats.grapples_started, stats.grapples_refused), (0, 1), "{stats:?}");
    sim.step(&TickActions::NEUTRAL);
    assert!(!grappling(&sim, actor));
}

/// An anchor grappled only from its far side, one below her hands and one behind her are each refused before any
/// cast; the same anchor's cone turned toward her takes it.
#[test]
fn an_anchors_cone_height_and_bearing_refuse_a_press() {
    let refused = [
        anchor("far_side", GAP, 8.0, ", facing: Some((yaw_degrees: 0.0, within_degrees: 60.0))"),
        anchor("low", Vec3::new(0.0, 1.0, 4.0), 8.0, ""),
        anchor("behind", Vec3::new(0.0, 6.0, -4.0), 8.0, ""),
    ];
    for anchors in refused {
        let (mut sim, actor) = heroine(3.0, &anchors);
        assert_eq!(press_after(&mut sim, actor, 3), 0, "{anchors}");
        assert_eq!(sim.stats().grapples_refused, 1, "{anchors}");
        assert_eq!(sim.stats().grapples_started, 0, "{anchors}");
    }
    let facing_her =
        anchor("near_side", GAP, 8.0, ", facing: Some((yaw_degrees: 180.0, within_degrees: 60.0))");
    let (mut sim, actor) = heroine(3.0, &facing_her);
    assert_eq!(press_after(&mut sim, actor, 3), 1);
    assert_eq!(sim.stats().grapples_started, 1);
}

#[test]
fn short_offsets_still_have_a_bearing_and_both_cone_edges_count() {
    let away = ", facing: Some((yaw_degrees: 0.0, within_degrees: 60.0))";
    let sides = ", facing: Some((yaw_degrees: 180.0, within_degrees: 90.0))";
    for (x, z, cone, accepted) in [
        (0.0, 0.0, away, true),
        (0.0, 0.09, away, false),
        (0.0, 0.11, away, false),
        (0.0, -0.09, "", false),
        (0.0, -0.11, "", false),
        (-1.0, 0.0, sides, true),
        (1.0, 0.0, sides, true),
    ] {
        let anchors = anchor("side", Vec3::new(x, 6.0, z), 8.0, cone);
        let (mut sim, actor) = heroine(3.0, &anchors);
        assert_eq!(press_after(&mut sim, actor, 3), u64::from(accepted), "{anchors}");
        assert_eq!(sim.stats().grapples_started, u64::from(accepted), "{anchors}");
        assert_eq!(sim.stats().grapples_refused, u64::from(!accepted), "{anchors}");
    }
}

/// Of two anchors in reach, the nearer is grappled.
#[test]
fn the_nearest_anchor_in_reach_is_grappled() {
    let anchors = format!("{}, {}", anchor("further", Vec3::new(0.0, 7.0, 6.0), 12.0, ""), gap());
    let (mut sim, actor) = heroine(3.0, &anchors);
    assert_eq!(press_after(&mut sim, actor, 3), 1);
    run_to(&mut sim, actor, u64::from(PULL));
    let at = feet(&sim, actor);
    assert!((at - (GAP - Vec3::Y * GRAPPLE_HANG)).length() < 0.05, "under the nearer: {at}");
}

/// On the ground a press jumps, an anchor in reach or not, and weighs none.
#[test]
fn on_the_ground_a_press_jumps() {
    let (mut sim, actor) = heroine(0.0, &anchor("over", Vec3::new(0.0, 4.0, 2.0), 8.0, ""));
    for _ in 0..10 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert_eq!(sim.actor(actor).unwrap().controller.state.mode, GroundMode::Grounded);
    sim.step(&act(actor, Buttons::JUMP));
    sim.step(&TickActions::NEUTRAL);
    let stats = sim.stats();
    assert_eq!((stats.grapple_casts, stats.grapples_started, stats.grapples_refused), (0, 0, 0), "{stats:?}");
    assert!(sim.actor(actor).unwrap().controller.state.velocity.y > 0.0, "she jumped");
}

/// A press while a move runs grapples nothing: an attack in a fall takes the stick, and a press of jump in it
/// weighs no anchor.
#[test]
fn a_press_while_a_move_runs_grapples_nothing() {
    let (mut sim, actor) = heroine(6.0, &gap());
    sim.step(&TickActions::NEUTRAL);
    sim.step(&act(actor, Buttons::LIGHT));
    let mut ticks = 0;
    while sim.actor(actor).unwrap().moves.current.is_none() {
        sim.step(&TickActions::NEUTRAL);
        ticks += 1;
        assert!(ticks < 5, "the attack started");
    }
    sim.step(&act(actor, Buttons::JUMP));
    let stats = sim.stats();
    assert_eq!((stats.grapple_casts, stats.grapples_started, stats.grapples_refused), (0, 0, 0), "{stats:?}");
    assert!(!grappling(&sim, actor));
}

/// A press in a glide with an anchor in reach grapples it, which ends the glide, rather than dropping it.
#[test]
fn a_glides_press_grapples_an_anchor_in_reach() {
    let at = Vec3::new(0.0, 18.0, 14.0);
    let (mut sim, actor) = heroine(16.0, &anchor("high", at, 12.0, ""));
    assert_eq!(press_after(&mut sim, actor, 2), 0, "out of reach: the press opens a glide");
    assert_eq!(sim.stats().glides_started, 1);
    // Her hands are her capsule's top, 1.6 m over her feet.
    let mut ticks = 0;
    while (feet(&sim, actor) + Vec3::Y * 1.6 - at).length() > 11.5 {
        sim.step(&TickActions::NEUTRAL);
        ticks += 1;
        assert!(ticks < 120, "the glide came into the anchor's reach, at {}", feet(&sim, actor));
    }
    assert_eq!(sim.actor(actor).unwrap().controller.state.traversal, TraversalMode::Gliding);
    assert_eq!(press_after(&mut sim, actor, 0), 1, "one ray to the anchor");
    assert_eq!(sim.stats().grapples_started, 1, "{:?}", sim.stats());
    sim.step(&TickActions::NEUTRAL);
    assert!(grappling(&sim, actor));
    assert_eq!(sim.actor(actor).unwrap().controller.state.traversal, TraversalMode::None, "the glide ended");
}

/// A grappler defeated mid-swing stops swinging and falls to the floor: an opponent under the hang lands the blow.
/// Her health is tuned to one, and the anchor is low, so the hang is in the opponent's reach.
#[test]
fn a_defeat_mid_swing_ends_it() {
    let text = include_str!("../../../content/combat/player/player.moves.ron");
    let tuned = text.replacen("health: 300,", "health: 1,", 1);
    let running = replay::player_moves().unwrap();
    let set = replay::compile_document(&tuned, Some(&running)).unwrap().set;
    let profile = set.movement().copied().unwrap();
    let low = Vec3::new(0.0, 2.8, 2.5);
    let (mut sim, members) =
        grapplers(vec![floor()], &anchor("low", low, 6.0, ""), set, Vec3::new(0.0, 0.8, 0.0), 1);
    let actor = members[0];
    let opponent_moves = Some(sim.add_move_set(replay::test_moves().unwrap()));
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let opponent = sim
        .spawn(ActorSpawn {
            position: Vec3::new(0.0, 0.0, 3.5),
            yaw: PI,
            moves: opponent_moves,
            controller,
            ..ActorSpawn::default()
        })
        .unwrap();
    sim.step(&TickActions::NEUTRAL);
    sim.step(&act(actor, Buttons::JUMP));
    assert_eq!(sim.stats().grapples_started, 1, "{:?}", sim.stats());
    let mut defeated = false;
    for tick in 0..LENGTH + 10 {
        let buttons = if tick % 8 == 0 { Buttons::LIGHT } else { Buttons::NONE };
        let was = playing(&sim, actor);
        sim.step(&act(opponent, buttons));
        if sim.actor(actor).unwrap().fighter.is_defeated() {
            let swinging =
                was.is_some_and(|(name, at)| name == Name::new("grapple") && at >= u64::from(PULL));
            assert!(
                swinging,
                "tick {tick}: she was swinging when the blow fell ({was:?}), at {}",
                feet(&sim, actor)
            );
            defeated = true;
            break;
        }
    }
    assert!(defeated, "the blow defeated her, at {}", feet(&sim, actor));
    sim.step(&TickActions::NEUTRAL);
    assert!(!grappling(&sim, actor), "her defeat ended the swing: {:?}", playing(&sim, actor));
    for _ in 0..200 {
        sim.step(&TickActions::NEUTRAL);
    }
    let view = sim.actor(actor).unwrap();
    assert_eq!(view.controller.state.mode, GroundMode::Grounded, "fell to the floor: {}", view.position);
}

/// A party won't swap its grappler out: a press of swap mid-swing is refused while the grapple runs.
#[test]
fn a_party_swaps_nobody_out_of_a_swing() {
    let (mut sim, members) =
        grapplers(vec![floor()], &gap(), replay::player_moves().unwrap(), Vec3::new(0.0, 3.0, 0.0), 2);
    let party = members[0];
    press_after(&mut sim, party, 3);
    run_to(&mut sim, party, 10);
    sim.step(&act(party, Buttons::SWAP));
    for _ in 0..3 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert!(grappling(&sim, members[0]), "still swinging");
    assert_eq!(sim.stats().swaps, 0, "refused in the swing");
    assert_eq!(sim.party().on_field(party), members[0]);
}
