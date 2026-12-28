//! Climbing (M6 A16a), on the heroine's moves and numbers, one case a test: a press of jump in front of a face in
//! `Group::Climbable` grabs it; the stick climbs up and sideways at the profile's `climb_speed`, round an outside
//! corner and an inside one, square or open, each a turn over a few ticks (M6 A16c), which a press, stamina's end,
//! a move or something in the way ends by letting go and a top-out waits for; a climb to the top tops out by a
//! mantle; a press lets go; a face that isn't tagged is never grabbed; stamina's end lets go, and stamina off never
//! does; a party won't swap off a face. Each case says what its ticks cast: the probes for one climber, by count.

use sapphire_gameplay::{
    ActorActions, ActorId, ActorSpawn, Buttons, GroundMode, Lip, PartyTuning, Place, SimConfig, Simulation,
    Stick, TickActions, TraversalMode, replay,
};
use sapphire_math::{Vec3, det};
use sapphire_moves::MoveSet;
use sapphire_physics::{
    ColliderId, Group, GroupMask, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape,
};

/// Where the wall's face is: a block from z 1 on, across x −3 to 3, facing −Z toward the heroine.
const FACE_Z: f32 = 1.0;
/// How far from the face her axis stands before she presses: 0.15 m clear of her capsule, within her reach.
const STANDS_OFF: f32 = 0.45;
/// Where her axis holds a face: her radius and the hold's gap off it.
const HOLDS_AT: f32 = 0.3 + 0.02;
/// The heroine's climbing speed, the profile's default.
const CLIMB_SPEED: f32 = 1.5;

fn block(id: u32, min: Vec3, max: Vec3, memberships: GroupMask) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: (max - min) * 0.5 }),
        pose: Pose::at((min + max) * 0.5),
        memberships,
    }
}

fn climbable() -> GroupMask {
    Group::World | Group::Climbable
}

fn floor() -> StaticCollider {
    block(0, Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0), Group::World.mask())
}

/// A wall `height` tall and 2 m deep, its face at [`FACE_Z`], in `memberships`.
fn wall(height: f32, memberships: GroupMask) -> StaticCollider {
    block(1, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(3.0, height, FACE_Z + 2.0), memberships)
}

/// A climbable block standing out from the wall's face at its east end, toward her: its west side meets the face
/// in an inside corner at x 3.
fn wing() -> StaticCollider {
    block(2, Vec3::new(3.0, 0.0, FACE_Z - 2.0), Vec3::new(5.0, 6.0, FACE_Z), climbable())
}

/// A climbable wing like [`wing`], its side opened `open` radians from square, away from the face: its side meets
/// the face in the same inside corner at x 3 and faces back west and toward her, a turn of 90° less `open` from
/// the face, as the inside of an octagonal room is.
fn open_wing(open: f32) -> StaticCollider {
    let (sin, cos) = det::sin_cos(open);
    // The side's normal, and the way along it from the corner toward her.
    let side = Vec3::new(-cos, 0.0, -sin);
    let along = Vec3::new(sin, 0.0, -cos);
    let corner = Vec3::new(3.0, 3.0, FACE_Z);
    let center = corner + along - side;
    StaticCollider {
        id: ColliderId(2),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(1.0, 3.0, 1.0) }),
        pose: Pose::new(center, det::quat_from_rotation_y(-open)),
        memberships: climbable(),
    }
}

/// The heroine's moves, her document's movement given `stamina` seconds if it's `Some`.
fn heroine_moves(stamina: Option<f32>) -> MoveSet {
    let running = replay::player_moves().unwrap();
    let Some(seconds) = stamina else { return running };
    let text = include_str!("../../../content/combat/player/player.moves.ron");
    let tuned = text.replacen(
        "swim_speed: 2.5,\n",
        &format!("swim_speed: 2.5,\n                stamina: Some({seconds:?}),\n"),
        1,
    );
    assert_ne!(tuned, text, "the document's movement still ends at its swimming speed");
    let set = replay::compile_document(&tuned, Some(&running)).unwrap().set;
    assert_eq!(set.movement().unwrap().stamina, Some(seconds));
    set
}

/// The heroine on her moves, with `stamina`, at `x` before the wall's face facing it, on `statics`.
fn heroine_with(statics: Vec<StaticCollider>, x: f32, stamina: Option<f32>) -> (Simulation, ActorId) {
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(PhysicsWorld::new(statics, sim.body_capacity()).unwrap()).unwrap();
    let set = heroine_moves(stamina);
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let at = Vec3::new(x, 0.0, FACE_Z - STANDS_OFF);
    let id =
        sim.spawn(ActorSpawn { position: at, yaw: 0.0, moves, controller, ..ActorSpawn::default() }).unwrap();
    // A spawn starts in the air: its first ticks find the floor.
    for _ in 0..10 {
        sim.step(&TickActions::NEUTRAL);
    }
    (sim, id)
}

fn heroine(statics: Vec<StaticCollider>, x: f32) -> (Simulation, ActorId) {
    heroine_with(statics, x, None)
}

fn act(actor: ActorId, buttons: Buttons, stick: Stick) -> TickActions {
    let mut actions = TickActions::NEUTRAL;
    actions.set(actor, ActorActions { buttons, stick }).unwrap();
    actions
}

/// A full stick toward +Z (toward the face), +X or the other ways.
const TOWARD: Stick = Stick::new(0, 127);
const EAST: Stick = Stick::new(127, 0);
const AWAY: Stick = Stick::new(0, -127);

fn feet(sim: &Simulation, actor: ActorId) -> Vec3 {
    sim.actor(actor).unwrap().position
}

fn climbing(sim: &Simulation, actor: ActorId) -> bool {
    let state = sim.actor(actor).unwrap().controller.state;
    assert_eq!(
        state.traversal == TraversalMode::Climbing,
        state.climb.is_some(),
        "the mode and the hold agree"
    );
    state.climb.is_some()
}

fn normal(sim: &Simulation, actor: ActorId) -> Vec3 {
    sim.actor(actor).unwrap().controller.state.climb.expect("climbing").normal
}

/// Steps once with `stick` and `buttons`, returning what the step's climbing cast.
fn step(sim: &mut Simulation, actor: ActorId, buttons: Buttons, stick: Stick) -> u64 {
    let before = sim.stats().climb_casts;
    sim.step(&act(actor, buttons, stick));
    sim.stats().climb_casts - before
}

/// Grabs the face in front of her, and settles onto it with a tick hanging still.
fn grab(sim: &mut Simulation, actor: ActorId) {
    // The press looks for a face with one ray, and the same step's climb holds it to the gap: the hold's ray and
    // the sweep in.
    assert_eq!(step(sim, actor, Buttons::JUMP, Stick::CENTER), 3, "a grab and its first hold");
    assert!(climbing(sim, actor), "it grabbed the face");
    assert_eq!(step(sim, actor, Buttons::NONE, Stick::CENTER), 1, "then the hold's ray alone");
}

/// A press in front of a climbable face grabs it: she hangs at the hold's gap off it, facing it, with no fall,
/// and a tick hanging still casts only the hold's ray.
#[test]
fn a_press_before_a_climbable_face_grabs_it() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 0.0);
    grab(&mut sim, actor);
    let held = feet(&sim, actor);
    for _ in 0..60 {
        assert_eq!(step(&mut sim, actor, Buttons::NONE, Stick::CENTER), 1, "hanging still: the hold's ray");
    }
    let view = sim.actor(actor).unwrap();
    assert!(climbing(&sim, actor));
    assert!((view.position - held).length() < 1e-5, "no fall: {} from {held}", view.position);
    assert!((view.position.z - (FACE_Z - HOLDS_AT)).abs() < 1e-3, "at the gap: {}", view.position);
    assert!((normal(&sim, actor) - Vec3::NEG_Z).length() < 1e-5);
    assert!(det::wrap_angle(view.yaw).abs() < 1e-5, "facing the face: {}", view.yaw);
    assert_eq!(view.controller.state.mode, GroundMode::Airborne);
    assert_eq!(sim.stats().climbs_started, 1);
    assert!(!view.controller.state.events.jumped, "the press grabbed, and didn't jump");
}

#[test]
fn a_climbable_wall_must_be_the_first_solid_face() {
    for group in [Group::World, Group::CharacterBlocker, Group::CameraBlocker] {
        let cover = block(2, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(3.0, 6.0, FACE_Z + 0.1), group.mask());
        let mut behind = wall(6.0, climbable());
        behind.pose.position.z += 0.2;
        let (mut sim, actor) = heroine(vec![floor(), cover, behind], 0.0);
        step(&mut sim, actor, Buttons::JUMP, Stick::CENTER);
        assert_eq!(climbing(&sim, actor), group == Group::CameraBlocker, "{group:?}");
    }
}

/// The stick toward the face climbs straight up it at the climbing speed, each tick a sweep and the hold's ray.
#[test]
fn the_stick_toward_the_face_climbs_up_it() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 0.0);
    grab(&mut sim, actor);
    let from = feet(&sim, actor);
    for _ in 0..60 {
        assert_eq!(step(&mut sim, actor, Buttons::NONE, TOWARD), 2, "a sweep and the hold");
    }
    let to = feet(&sim, actor);
    let rose = to.y - from.y;
    // A full stick is 127 of 127: a second at the climbing speed.
    assert!((rose - CLIMB_SPEED).abs() < 0.01, "rose {rose}");
    assert!((to.x - from.x).abs() < 1e-4 && (to.z - from.z).abs() < 1e-4, "straight up: {from} to {to}");
    assert!(climbing(&sim, actor));
}

/// The stick along the face moves along it, level, at the climbing speed, each tick a sweep, the hold's ray and
/// the ray ahead for an inside corner.
#[test]
fn the_stick_along_the_face_climbs_sideways() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], -2.0);
    grab(&mut sim, actor);
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    let from = feet(&sim, actor);
    for _ in 0..60 {
        assert_eq!(step(&mut sim, actor, Buttons::NONE, EAST), 3, "a sweep, the hold and the ray ahead");
    }
    let to = feet(&sim, actor);
    assert!((to.x - from.x - CLIMB_SPEED).abs() < 0.01, "east by a second's climb: {from} to {to}");
    assert!(
        (to.y - from.y).abs() < 1e-4 && (to.z - from.z).abs() < 1e-4,
        "level, on the face: {from} to {to}"
    );
}

/// Whether she's being carried round a corner (M6 A16c).
fn turning(sim: &Simulation, actor: ActorId) -> bool {
    sim.actor(actor).unwrap().controller.state.climb.is_some_and(|hold| hold.turn.is_some())
}

/// What a corner's turn did, from the tick that found the corner to the one that ended the turn.
#[derive(Debug)]
struct Turned {
    /// What the tick that found the corner cast.
    found: u64,
    /// The ticks the turn took after it, through the one that ended it, and what they cast.
    ticks: u32,
    casts: u64,
    /// The most her yaw turned on one of them, in radians, and the most and the least her feet moved, in metres.
    most_turn: f32,
    most_step: f32,
    least_step: f32,
    /// How far her feet went along the turn's path, tick by tick.
    path: f32,
}

/// One tick's climb at the climbing speed, in metres.
const CLIMB_TICK: f32 = CLIMB_SPEED / 60.0;
/// The most a turn turns her a tick: 6°.
const MOST_TURN: f32 = 6.0 * std::f32::consts::PI / 180.0;

/// Steps with `stick` until a corner's turn starts, within 120 ticks, and then until it ends.
fn turn_corner(sim: &mut Simulation, actor: ActorId, stick: Stick) -> Turned {
    let mut found = None;
    for _ in 0..120 {
        let casts = step(sim, actor, Buttons::NONE, stick);
        if turning(sim, actor) {
            found = Some(casts);
            break;
        }
    }
    let found = found.expect("it found a corner");
    let mut turned =
        Turned { found, ticks: 0, casts: 0, most_turn: 0.0, most_step: 0.0, least_step: f32::MAX, path: 0.0 };
    while turning(sim, actor) {
        let (yaw, at) = (sim.actor(actor).unwrap().yaw, feet(sim, actor));
        turned.casts += step(sim, actor, Buttons::NONE, stick);
        turned.ticks += 1;
        assert!(climbing(sim, actor), "it holds on through the turn: {turned:?}");
        assert!(turned.ticks < 120, "the turn ends: {turned:?}");
        let moved = (feet(sim, actor) - at).length();
        turned.most_turn = turned.most_turn.max(det::wrap_angle(sim.actor(actor).unwrap().yaw - yaw).abs());
        turned.most_step = turned.most_step.max(moved);
        turned.least_step = turned.least_step.min(moved);
        turned.path += moved;
    }
    turned
}

/// Past the face's east end she is carried round its outside corner onto the wall's east side over the turn's
/// ticks, at the climbing speed and never more than 6° of turn a tick, and holds it at the gap, facing it.
#[test]
fn climbing_sideways_rounds_an_outside_corner() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 2.0);
    grab(&mut sim, actor);
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    let height = feet(&sim, actor).y;
    let turned = turn_corner(&mut sim, actor, EAST);
    // The sweep along the face, the hold that misses, the corner's ray, the hold where the turn will end and the
    // two sweeps round that find room there.
    assert_eq!(turned.found, 6, "the tick finding the corner: {turned:?}");
    // A quarter circle round the edge at the hold's distance off it, and on 5 cm onto the new face: about 0.55 m,
    // 23 ticks at the climbing speed. Each a sweep, and the last the hold too.
    assert_eq!(turned.ticks, 23, "{turned:?}");
    assert_eq!(turned.casts, u64::from(turned.ticks) + 1, "{turned:?}");
    assert!(turned.most_turn <= MOST_TURN + 1e-4, "never a quarter turn in a tick: {turned:?}");
    assert!(
        turned.most_step <= CLIMB_TICK * 1.01 && turned.least_step >= CLIMB_TICK * 0.9,
        "at the climbing speed: {turned:?}"
    );
    let view = sim.actor(actor).unwrap();
    assert!((normal(&sim, actor) - Vec3::X).length() < 1e-5);
    assert!(
        (view.position.x - (3.0 + HOLDS_AT)).abs() < 1e-3,
        "at the gap off the east side: {}",
        view.position
    );
    assert!(view.position.z > FACE_Z, "round the corner: {}", view.position);
    assert!((view.position.y - height).abs() < 1e-4, "level: {}", view.position);
    let facing = det::direction_from_yaw(view.yaw);
    assert!((facing - Vec3::NEG_X).length() < 1e-4, "facing the east side: {facing}");
    // The stick held east keeps the meaning it had on the face: on round the corner along the east side, level,
    // never down it.
    let z = view.position.z;
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, EAST);
    }
    let on = feet(&sim, actor);
    assert!(on.z > z + 0.4 && (on.y - height).abs() < 1e-4, "carried on along the east side: {on}");
    assert!((normal(&sim, actor) - Vec3::X).length() < 1e-5, "still on it");
    // Released and pushed east again, it reads against the east side: away from it, down.
    step(&mut sim, actor, Buttons::NONE, Stick::CENTER);
    step(&mut sim, actor, Buttons::NONE, EAST);
    assert!(feet(&sim, actor).y < height, "{}", feet(&sim, actor));
}

/// Climbing east along the face into the wing standing out from it, she is carried onto the wing's side along an
/// arc that cuts the corner, over the turn's ticks at the climbing speed and no more than 6° a tick, facing it at
/// the gap when it ends.
#[test]
fn climbing_sideways_turns_an_inside_corner() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable()), wing()], 1.5);
    grab(&mut sim, actor);
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    let height = feet(&sim, actor).y;
    let turned = turn_corner(&mut sim, actor, EAST);
    // The sweep along the face, the hold, the ray ahead that meets the wing and the hold where the turn will end.
    assert_eq!(turned.found, 4, "the tick finding the corner: {turned:?}");
    // A quarter circle a little under 0.25 m across, as far as the wing was ahead: as long at the climbing speed as
    // a quarter turn at 6° a tick. Each tick a sweep, and the last the hold too.
    assert_eq!(turned.ticks, 15, "{turned:?}");
    assert_eq!(turned.casts, u64::from(turned.ticks) + 1, "{turned:?}");
    assert!(turned.most_turn <= MOST_TURN + 1e-4, "never a quarter turn in a tick: {turned:?}");
    assert!(turned.most_step <= CLIMB_TICK * 1.01, "never faster than the climbing speed: {turned:?}");
    assert!(turned.path > 0.3 && turned.path < 0.4, "round the arc: {turned:?}");
    let view = sim.actor(actor).unwrap();
    assert!((normal(&sim, actor) - Vec3::NEG_X).length() < 1e-5);
    assert!((view.position.x - (3.0 - HOLDS_AT)).abs() < 1e-3, "at the gap off the wing: {}", view.position);
    let off = FACE_Z - HOLDS_AT - view.position.z;
    assert!(off > 0.2 && off < 0.25, "off the face by the arc: {}", view.position);
    assert!((view.position.y - height).abs() < 1e-4, "level: {}", view.position);
    let facing = det::direction_from_yaw(view.yaw);
    assert!((facing - Vec3::X).length() < 1e-4, "facing the wing: {facing}");
    // The stick held east keeps the meaning it had on the face: on along the wing's side, away from the face,
    // level.
    let z = view.position.z;
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, EAST);
    }
    let on = feet(&sim, actor);
    assert!(on.z < z - 0.4 && (on.y - height).abs() < 1e-4, "on along the wing: {on}");
    // Released and pushed east again, it reads against the wing's side: toward it, up.
    step(&mut sim, actor, Buttons::NONE, Stick::CENTER);
    step(&mut sim, actor, Buttons::NONE, EAST);
    assert!(feet(&sim, actor).y > height, "{}", feet(&sim, actor));
}

/// Climbing east into an open inside corner, a wing opened 30° to 44° from square (a turn of 60° down to 46°), she
/// is carried onto the wing's side and holds it at the gap, facing it: the carry's path never meets the new face.
#[test]
fn climbing_sideways_turns_an_open_inside_corner() {
    // How far open, and the least and most ticks its turn takes: the fillet's radius is as far as she was from
    // meeting the side when the ray ahead found it, which is less than a quarter turn's 0.25 m at a square corner.
    for (degrees, ticks) in [(30.0_f32, 13..=15), (35.0, 11..=14), (40.0, 9..=12), (44.0, 8..=10)] {
        let open = degrees.to_radians();
        let side = Vec3::new(-det::cos(open), 0.0, -det::sin(open));
        let along = Vec3::new(det::sin(open), 0.0, -det::cos(open));
        let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable()), open_wing(open)], 1.5);
        grab(&mut sim, actor);
        for _ in 0..20 {
            step(&mut sim, actor, Buttons::NONE, TOWARD);
        }
        let height = feet(&sim, actor).y;
        let turned = turn_corner(&mut sim, actor, EAST);
        assert!(climbing(&sim, actor), "{degrees}°: it holds the wing: {turned:?}");
        // Found ahead, and cut along the fillet: the sweep, the hold, the ray ahead and the hold where it ends.
        assert_eq!(turned.found, 4, "{degrees}°: found ahead: {turned:?}");
        assert!(ticks.contains(&turned.ticks), "{degrees}°: {turned:?}");
        assert!(
            turned.most_turn <= MOST_TURN + 1e-4,
            "{degrees}°: never a quarter turn in a tick: {turned:?}"
        );
        assert!(turned.most_step <= CLIMB_TICK * 1.01, "{degrees}°: at the climbing speed: {turned:?}");
        assert!(
            (normal(&sim, actor) - side).length() < 1e-4,
            "{degrees}°: on the wing: {}",
            normal(&sim, actor)
        );
        let view = sim.actor(actor).unwrap();
        // Her axis's distance off the wing's side, whose plane passes the corner.
        let corner = Vec3::new(3.0, view.position.y, FACE_Z);
        let off = (view.position - corner).dot(side);
        assert!(
            (off - HOLDS_AT).abs() < 1e-3,
            "{degrees}°: at the gap off the wing: {off} at {}",
            view.position
        );
        assert!((view.position.y - height).abs() < 1e-4, "{degrees}°: level: {}", view.position);
        let facing = det::direction_from_yaw(view.yaw);
        assert!((facing + side).length() < 1e-3, "{degrees}°: facing the wing: {facing}");
        // And on along it, away from the corner.
        let from = view.position.dot(along);
        for _ in 0..20 {
            step(&mut sim, actor, Buttons::NONE, EAST);
        }
        assert!(climbing(&sim, actor), "{degrees}°: still on the wing");
        let on = feet(&sim, actor).dot(along);
        assert!(on > from + 0.4, "{degrees}°: on along the wing: {from} to {on}");
    }
}

/// Grabbing the face just short of an open inside corner, a wing opened 30° from square, her first tick east
/// sweeps into the wing's side: she turns onto it where she is, from the sweep and the corner's ray, and holds it
/// at the gap measured square to it.
#[test]
fn climbing_sideways_into_an_open_inside_corner_turns_where_it_is() {
    let open = 30.0_f32.to_radians();
    let side = Vec3::new(-det::cos(open), 0.0, -det::sin(open));
    // 0.33 m square off the side once she holds the face, so the first tick's sweep meets it.
    let x = 3.0 - (0.33 - HOLDS_AT * det::sin(open)) / det::cos(open);
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable()), open_wing(open)], x);
    grab(&mut sim, actor);
    let height = feet(&sim, actor).y;
    let turned = turn_corner(&mut sim, actor, EAST);
    assert_eq!(turned.found, 2, "the sweep into the side and the corner's ray: {turned:?}");
    assert!(climbing(&sim, actor), "it holds the wing: {turned:?}");
    assert!(turned.most_turn <= MOST_TURN + 1e-4, "{turned:?}");
    assert!((normal(&sim, actor) - side).length() < 1e-4, "on the wing: {}", normal(&sim, actor));
    let view = sim.actor(actor).unwrap();
    let off = (view.position - Vec3::new(3.0, view.position.y, FACE_Z)).dot(side);
    assert!((off - HOLDS_AT).abs() < 1e-3, "at the gap off the wing: {off} at {}", view.position);
    assert!((view.position.y - height).abs() < 1e-4, "level: {}", view.position);
}

/// A climb to the top of a 3 m wall with a 3 m wing at its east end: her hands at the lip, she goes east into
/// the inside corner, and partway round it the stick turns up and east. The top-out waits for the turn's end,
/// and comes once it has ended.
#[test]
fn a_top_out_waits_for_a_corners_turn() {
    let short_wing = block(2, Vec3::new(3.0, 0.0, FACE_Z - 2.0), Vec3::new(5.0, 3.0, FACE_Z), climbable());
    let (mut sim, actor) = heroine(vec![floor(), wall(3.0, climbable()), short_wing], 1.5);
    grab(&mut sim, actor);
    let mut reached = false;
    for _ in 0..200 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
        let hold = sim.actor(actor).unwrap().controller.state.climb.expect("climbing");
        if hold.lip == Lip::Reached {
            reached = true;
            break;
        }
    }
    assert!(reached, "its hands reached the lip");
    into_the_turn(&mut sim, actor, 2);
    let up_east = Stick::new(127, 127);
    let mut turned_at = None;
    for tick in 0..60 {
        step(&mut sim, actor, Buttons::NONE, up_east);
        if turned_at.is_none() {
            assert_eq!(sim.stats().climb_top_outs, 0, "tick {tick}: a top-out mid-turn");
            if !turning(&sim, actor) {
                turned_at = Some(tick);
            }
        }
        if !climbing(&sim, actor) {
            break;
        }
    }
    let turned_at = turned_at.expect("the turn ended");
    assert_eq!(sim.stats().climb_top_outs, 1, "it topped out once the turn ended, at {turned_at}");
}

/// A diagonal stick into an inside corner, up and toward the wing, turns onto the wing once and stays there:
/// the stick keeps the meaning it had on the face, up and along away from it, so it never pushes her back.
#[test]
fn a_diagonal_into_an_inside_corner_turns_once() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable()), wing()], 1.5);
    grab(&mut sim, actor);
    let start = feet(&sim, actor);
    let mut normals = vec![normal(&sim, actor)];
    // About 70 ticks to the corner, 15 turning and 60 held into it.
    for _ in 0..145 {
        step(&mut sim, actor, Buttons::NONE, Stick::new(127, 127));
        let now = normal(&sim, actor);
        if !turning(&sim, actor) && (now - *normals.last().unwrap()).length() > 1e-3 {
            normals.push(now);
        }
    }
    assert_eq!(normals.len(), 2, "turned once: {normals:?}");
    assert!((normals[1] - Vec3::NEG_X).length() < 1e-5, "onto the wing: {normals:?}");
    let end = feet(&sim, actor);
    assert!(end.y > start.y + 0.5, "it climbed: {end}");
    assert!(end.z < FACE_Z - HOLDS_AT - 0.2, "along the wing, away from the face: {end}");
}

/// Steps east from the face's east end until the turn round the outside corner has run `ticks` ticks.
fn into_the_turn(sim: &mut Simulation, actor: ActorId, ticks: u32) {
    for _ in 0..120 {
        if turning(sim, actor) {
            break;
        }
        step(sim, actor, Buttons::NONE, EAST);
    }
    assert!(turning(sim, actor), "a turn started");
    for _ in 0..ticks {
        step(sim, actor, Buttons::NONE, EAST);
    }
    assert!(turning(sim, actor), "still turning");
}

/// Someone steps into the way round the outside corner once her turn has started: the carry's sweep meets their
/// capsule and stops short, and she lets go there, clear of them, and falls to the floor.
#[test]
fn a_turn_stopped_short_lets_go() {
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(
        PhysicsWorld::new(vec![floor(), wall(6.0, climbable())], sim.body_capacity()).unwrap(),
    )
    .unwrap();
    let set = replay::player_moves().unwrap();
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let spawn = |sim: &mut Simulation, position: Vec3| {
        sim.spawn(ActorSpawn { position, yaw: 0.0, moves, controller, ..ActorSpawn::default() }).unwrap()
    };
    let actor = spawn(&mut sim, Vec3::new(2.0, 0.0, FACE_Z - STANDS_OFF));
    let bystander = spawn(&mut sim, Vec3::new(-2.0, 0.0, -3.0));
    for _ in 0..10 {
        sim.step(&TickActions::NEUTRAL);
    }
    grab(&mut sim, actor);
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    into_the_turn(&mut sim, actor, 1);
    // Off the wall's east side, clear of her where she is, in the way of her path round the edge.
    let there = Vec3::new(3.65, 0.0, FACE_Z);
    sim.teleport(bystander, Place { position: there, yaw: 0.0 }).unwrap();
    let mut on = 1;
    while climbing(&sim, actor) {
        step(&mut sim, actor, Buttons::NONE, EAST);
        on += 1;
        assert!(on < 40, "it never let go");
    }
    assert!(on > 2 && on < 20, "it let go partway round: {on} ticks");
    let view = sim.actor(actor).unwrap();
    assert_eq!(view.controller.state.traversal, TraversalMode::None);
    let apart = Vec3::new(view.position.x - there.x, 0.0, view.position.z - there.z).length();
    assert!(apart > 2.0 * 0.3, "clear of them: {}", view.position);
    for _ in 0..90 {
        sim.step(&TickActions::NEUTRAL);
    }
    let view = sim.actor(actor).unwrap();
    assert_eq!(view.controller.state.mode, GroundMode::Grounded);
    assert!(view.position.y.abs() < 1e-3, "on the floor: {}", view.position);
}

/// A press of jump partway round a corner lets go there, as on a face: she falls, and stands on the floor.
#[test]
fn a_press_mid_corner_lets_go() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 2.0);
    grab(&mut sim, actor);
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    into_the_turn(&mut sim, actor, 8);
    assert_eq!(step(&mut sim, actor, Buttons::JUMP, EAST), 0, "a let-go casts nothing of a climb's");
    assert!(!climbing(&sim, actor), "it let go");
    for _ in 0..90 {
        sim.step(&TickActions::NEUTRAL);
    }
    let view = sim.actor(actor).unwrap();
    assert_eq!(view.controller.state.mode, GroundMode::Grounded);
    assert!(view.position.y.abs() < 1e-3, "on the floor: {}", view.position);
}

/// An attack pressed partway round a corner is a move taking the stick, which lets go there, as on a face.
#[test]
fn a_move_mid_corner_lets_go() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 2.0);
    grab(&mut sim, actor);
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    into_the_turn(&mut sim, actor, 8);
    for _ in 0..3 {
        step(&mut sim, actor, Buttons::LIGHT, EAST);
        if !climbing(&sim, actor) {
            break;
        }
    }
    assert!(!climbing(&sim, actor), "the move let go of the face");
    for _ in 0..120 {
        sim.step(&TickActions::NEUTRAL);
    }
    let view = sim.actor(actor).unwrap();
    assert_eq!(view.controller.state.mode, GroundMode::Grounded);
    assert!(view.position.y.abs() < 1e-3, "on the floor: {}", view.position);
}

/// Stamina that runs out partway round a corner lets go there.
#[test]
fn staminas_end_mid_corner_lets_go() {
    // Where the turn starts and how long it takes, with stamina off, from the grab.
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 2.0);
    grab(&mut sim, actor);
    let mut ticks = 2;
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    ticks += 20;
    while !turning(&sim, actor) {
        step(&mut sim, actor, Buttons::NONE, EAST);
        ticks += 1;
    }
    // Out ten ticks into the turn.
    let stamina = f64::from(ticks + 10) / 60.0;
    let (mut sim, actor) = heroine_with(vec![floor(), wall(6.0, climbable())], 2.0, Some(stamina as f32));
    grab(&mut sim, actor);
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    into_the_turn(&mut sim, actor, 5);
    let mut on = 5;
    while climbing(&sim, actor) {
        assert!(turning(&sim, actor), "it let go before the turn ended");
        step(&mut sim, actor, Buttons::NONE, EAST);
        on += 1;
        assert!(on < 21, "it never let go");
    }
    assert!(on >= 9, "it let go when its stamina ran out, {on} ticks into the turn");
    assert_eq!(sim.actor(actor).unwrap().controller.state.traversal, TraversalMode::None);
}

/// The stick released partway round a corner: the turn carries on to its end, where it holds the east side, and
/// the stick lets go of the meaning it had on the face, so pushed east again it climbs down the east side.
#[test]
fn the_stick_released_mid_corner_carries_on_and_lets_go_of_its_meaning() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 2.0);
    grab(&mut sim, actor);
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    let height = feet(&sim, actor).y;
    into_the_turn(&mut sim, actor, 5);
    let mut ticks = 0;
    while turning(&sim, actor) {
        step(&mut sim, actor, Buttons::NONE, Stick::CENTER);
        ticks += 1;
        assert!(ticks < 40, "the turn never ended");
    }
    assert!(climbing(&sim, actor), "it holds the east side");
    assert!((normal(&sim, actor) - Vec3::X).length() < 1e-5);
    let hold = sim.actor(actor).unwrap().controller.state.climb.unwrap();
    assert_eq!(hold.latched, sapphire_math::Vec2::ZERO, "the latch let go");
    assert!((feet(&sim, actor).y - height).abs() < 1e-4, "level through the turn");
    step(&mut sim, actor, Buttons::NONE, EAST);
    assert!(feet(&sim, actor).y < height, "east is away from the east side, down: {}", feet(&sim, actor));
}

/// A party won't swap its climber partway round a corner: the turn carries on and the press waits.
#[test]
fn a_party_swaps_nobody_mid_corner() {
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(
        PhysicsWorld::new(vec![floor(), wall(6.0, climbable())], sim.body_capacity()).unwrap(),
    )
    .unwrap();
    let set = replay::player_moves().unwrap();
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let at = Vec3::new(2.0, 0.0, FACE_Z - STANDS_OFF);
    let members = [0, 1].map(|_| {
        sim.spawn(ActorSpawn { position: at, yaw: 0.0, moves, controller, ..ActorSpawn::default() }).unwrap()
    });
    sim.form_party(&members, PartyTuning { swap_cooldown: 10, rest: 10 }).unwrap();
    for _ in 0..30 {
        sim.step(&TickActions::NEUTRAL);
    }
    let party = members[0];
    grab(&mut sim, party);
    for _ in 0..20 {
        step(&mut sim, party, Buttons::NONE, TOWARD);
    }
    into_the_turn(&mut sim, party, 3);
    step(&mut sim, party, Buttons::SWAP, EAST);
    for _ in 0..3 {
        step(&mut sim, party, Buttons::NONE, EAST);
    }
    assert_eq!(sim.stats().swaps, 0, "refused partway round");
    assert_eq!(sim.party().on_field(party), members[0]);
    assert!(turning(&sim, members[0]), "and the turn carries on");
}

/// A tagged 2 m panel set into an untagged wall: a diagonal stick up and toward its side end brushes past the
/// end and still climbs, its lip still below, and the stick straight up climbs on from there.
#[test]
fn a_diagonal_at_a_side_end_still_climbs() {
    let panel = block(2, Vec3::new(-1.0, 0.0, FACE_Z), Vec3::new(1.0, 6.0, FACE_Z + 2.0), climbable());
    let west =
        block(3, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(-1.0, 6.0, FACE_Z + 2.0), Group::World.mask());
    let east = block(4, Vec3::new(1.0, 0.0, FACE_Z), Vec3::new(3.0, 6.0, FACE_Z + 2.0), Group::World.mask());
    let (mut sim, actor) = heroine(vec![floor(), panel, west, east], 0.0);
    grab(&mut sim, actor);
    let mut last = feet(&sim, actor);
    for tick in 0..90 {
        step(&mut sim, actor, Buttons::NONE, Stick::new(-127, 127));
        let now = feet(&sim, actor);
        assert!(now.y > last.y, "tick {tick}: it climbs at the end too: {now}");
        last = now;
    }
    assert!(last.x < -0.9, "it reached the side end: {last}");
    let hold = sim.actor(actor).unwrap().controller.state.climb.expect("climbing");
    assert_eq!(hold.lip, Lip::Below, "nowhere near the top");
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    assert!(feet(&sim, actor).y > last.y + 0.4, "straight up climbs on: {}", feet(&sim, actor));
}

/// A climb to the top of a 3 m wall: her hands reach its lip, and the stick still up tops out with the high
/// mantle onto its top, which stands her there, past the edge, out of the climb.
#[test]
fn a_climb_to_the_top_tops_out_by_a_mantle() {
    let (mut sim, actor) = heroine(vec![floor(), wall(3.0, climbable())], 0.0);
    grab(&mut sim, actor);
    let mut reached = false;
    let mut top_out = None;
    for _ in 0..200 {
        let before = sim.stats().climb_casts;
        // Up until the top-out, and then still, or the stick would run her off the top's far side.
        let stick = if top_out.is_none() { TOWARD } else { Stick::CENTER };
        sim.step(&act(actor, Buttons::NONE, stick));
        let state = sim.actor(actor).unwrap().controller.state;
        reached |= state.climb.is_some_and(|hold| hold.lip == Lip::Reached);
        if top_out.is_none() && sim.stats().climb_top_outs == 1 {
            top_out = Some(sim.stats().climb_casts - before);
        }
    }
    let view = sim.actor(actor).unwrap();
    assert!(reached, "its hands reached the lip");
    assert_eq!(top_out, Some(4), "the top-out's probe is a mantle's four casts");
    assert_eq!(sim.stats().mantles_started, 0, "a top-out isn't a press's mantle");
    assert!(!climbing(&sim, actor));
    assert_eq!(view.controller.state.mode, GroundMode::Grounded);
    assert!((view.position.y - 3.0).abs() < 0.01, "on the top: {}", view.position);
    assert!(view.position.z > FACE_Z + 0.3, "past the edge: {}", view.position);
}

/// A wall 3 m high with a taller part beside it, and a slab over the low part's top that refuses the top-out: along
/// the top to beside the taller part, by the stick sideways or up and sideways, and then straight up, she climbs on
/// up it, though her hands reached the low part's lip on the way.
#[test]
fn a_lip_reached_low_doesnt_hold_her_down_beside_a_taller_part() {
    for diagonal in [false, true] {
        let low = block(1, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(0.0, 3.0, FACE_Z + 2.0), climbable());
        let tall = block(2, Vec3::new(0.0, 0.0, FACE_Z), Vec3::new(3.0, 6.0, FACE_Z + 2.0), climbable());
        let slab =
            block(3, Vec3::new(-3.0, 3.5, FACE_Z), Vec3::new(0.0, 4.0, FACE_Z + 2.0), Group::World.mask());
        let (mut sim, actor) = heroine(vec![floor(), low, tall, slab], -1.5);
        grab(&mut sim, actor);
        for _ in 0..150 {
            step(&mut sim, actor, Buttons::NONE, TOWARD);
        }
        let held = feet(&sim, actor);
        let hold = sim.actor(actor).unwrap().controller.state.climb.expect("climbing");
        assert_eq!(hold.lip, Lip::Refused, "no room on the low part");
        // Along the low part's top at the climbing speed.
        for _ in 0..30 {
            assert_eq!(step(&mut sim, actor, Buttons::NONE, EAST), 3, "a sweep, the hold and ahead");
        }
        let along = feet(&sim, actor);
        assert!((along.x - held.x - 0.5 * CLIMB_SPEED).abs() < 0.01, "{held} to {along}");
        assert!((along.y - held.y).abs() < 1e-4, "level: {held} to {along}");
        for _ in 0..60 {
            step(&mut sim, actor, Buttons::NONE, if diagonal { Stick::new(127, 127) } else { EAST });
        }
        assert!(feet(&sim, actor).x > 0.0, "beside the taller part: {}", feet(&sim, actor));
        let from = feet(&sim, actor).y;
        for _ in 0..60 {
            step(&mut sim, actor, Buttons::NONE, TOWARD);
        }
        let rose = feet(&sim, actor).y - from;
        assert!((rose - CLIMB_SPEED).abs() < 0.03, "diagonal {diagonal}: rose {rose}");
    }
}

/// The stick held up and sideways at a top that refuses the top-out takes her along it first: past a part a little
/// taller, which would refuse her too, to where she tops out.
#[test]
fn a_diagonal_at_a_refused_top_goes_along_it_before_it_goes_up() {
    let part = |id, west, east, height| {
        let (min, max) = (Vec3::new(west, 0.0, FACE_Z), Vec3::new(east, height, FACE_Z + 2.0));
        block(id, min, max, climbable())
    };
    let slab = block(4, Vec3::new(-3.0, 3.5, FACE_Z), Vec3::new(1.0, 4.0, FACE_Z + 2.0), Group::World.mask());
    let wall = vec![floor(), part(1, -3.0, 0.0, 3.0), part(2, 0.0, 1.0, 3.3), part(3, 1.0, 3.0, 3.0), slab];
    let (mut sim, actor) = heroine(wall, -0.5);
    grab(&mut sim, actor);
    for _ in 0..100 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    let hold = sim.actor(actor).unwrap().controller.state.climb.expect("climbing");
    assert_eq!(hold.lip, Lip::Refused, "no room under the slab");
    for _ in 0..240 {
        if sim.stats().climb_top_outs == 0 {
            step(&mut sim, actor, Buttons::NONE, Stick::new(127, 127));
        }
    }
    assert_eq!(sim.stats().climb_top_outs, 1, "{}", feet(&sim, actor));
}

/// A stick held up is never quite straight, by hand or with the camera a little to one side. At a top that refuses the
/// top-out, beside a taller part, she still climbs on up it, rather than drift along the top without a rise.
#[test]
fn a_stick_not_quite_straight_up_climbs_the_taller_part_beside_a_refused_top() {
    for (sideways, up) in [(0, 127), (2, 127), (-2, 127), (22, 125), (-22, 125), (45, 118), (-45, 118)] {
        let low = block(1, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(0.0, 3.0, FACE_Z + 2.0), climbable());
        let tall = block(2, Vec3::new(0.0, 0.0, FACE_Z), Vec3::new(3.0, 6.0, FACE_Z + 2.0), climbable());
        let slab =
            block(3, Vec3::new(-3.0, 3.5, FACE_Z), Vec3::new(0.0, 4.0, FACE_Z + 2.0), Group::World.mask());
        let (mut sim, actor) = heroine(vec![floor(), low, tall, slab], -0.5);
        grab(&mut sim, actor);
        for _ in 0..100 {
            step(&mut sim, actor, Buttons::NONE, TOWARD);
        }
        let hold = sim.actor(actor).unwrap().controller.state.climb.expect("climbing");
        assert_eq!(hold.lip, Lip::Refused, "no room under the slab");
        for _ in 0..50 {
            step(&mut sim, actor, Buttons::NONE, EAST);
        }
        let beside = feet(&sim, actor);
        assert!(beside.x > 0.5, "beside the taller part: {beside}");
        for _ in 0..60 {
            step(&mut sim, actor, Buttons::NONE, Stick::new(sideways, up));
        }
        let to = feet(&sim, actor);
        assert!(to.y > beside.y + 0.8 * CLIMB_SPEED, "{sideways}, {up}: {beside} to {to}");
    }
}

/// Along a refused top by a diagonal to where the face she may hold ends beside a taller part, she climbs on up from
/// there: the push past the end moves her nowhere, and up is tried from where she held.
#[test]
fn a_diagonal_that_gets_no_further_along_a_refused_top_climbs_on() {
    let part = |id, west, east, height, memberships| {
        let (min, max) = (Vec3::new(west, 0.0, FACE_Z), Vec3::new(east, height, FACE_Z + 2.0));
        block(id, min, max, memberships)
    };
    let world = Group::World.mask();
    let slab = block(4, Vec3::new(-3.0, 3.5, FACE_Z), Vec3::new(0.0, 4.0, FACE_Z + 2.0), world);
    let wall = vec![
        floor(),
        part(1, -3.0, 0.0, 3.0, climbable()),
        part(2, 0.0, 1.0, 6.0, climbable()),
        part(3, 1.0, 3.0, 6.0, world),
        slab,
    ];
    let (mut sim, actor) = heroine(wall, -0.5);
    grab(&mut sim, actor);
    for _ in 0..100 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    let held = feet(&sim, actor);
    for _ in 0..180 {
        step(&mut sim, actor, Buttons::NONE, Stick::new(127, 127));
    }
    let to = feet(&sim, actor);
    assert!(climbing(&sim, actor) && to.y > held.y + 1.0, "{held} to {to}");
}

/// A base 3 m high with an upper part set back over its east half, and a slab over its west half that refuses the
/// top-out: along the base's top to beside the upper part, she climbs on up it where her capsule can follow her
/// hands, a skin back, and hangs on at the top, rather than fall, where it can't.
#[test]
fn a_part_set_back_over_a_top_drops_nobody() {
    for (back, climbs) in [(0.01, true), (0.02, false), (0.1, false), (0.35, false)] {
        for diagonal in [false, true] {
            let base = block(1, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(3.0, 3.0, FACE_Z + 2.0), climbable());
            let upper =
                block(2, Vec3::new(0.0, 3.0, FACE_Z + back), Vec3::new(3.0, 6.0, FACE_Z + 2.0), climbable());
            let slab = block(
                3,
                Vec3::new(-3.0, 3.5, FACE_Z),
                Vec3::new(0.0, 4.0, FACE_Z + 2.0),
                Group::World.mask(),
            );
            let (mut sim, actor) = heroine(vec![floor(), base, upper, slab], -0.5);
            grab(&mut sim, actor);
            for _ in 0..150 {
                step(&mut sim, actor, Buttons::NONE, TOWARD);
            }
            let top = feet(&sim, actor).y;
            for _ in 0..60 {
                step(&mut sim, actor, Buttons::NONE, if diagonal { Stick::new(127, 127) } else { EAST });
            }
            for _ in 0..60 {
                step(&mut sim, actor, Buttons::NONE, TOWARD);
            }
            let what = format!("{back} m back, diagonal {diagonal}: {}", feet(&sim, actor));
            assert!(climbing(&sim, actor), "{what}");
            assert!(feet(&sim, actor).x > 0.0, "{what}");
            assert_eq!(feet(&sim, actor).y > top + 1.0, climbs, "{what}");
            assert!(climbs || (feet(&sim, actor).y - top).abs() < 1e-4, "{what}");
        }
    }
}

/// Straight up from under a part set back too far for her capsule to follow her hands, or sideways onto one, she
/// stays where she held rather than fall: at the lower part's lip, which refuses her a top-out, or at its side.
#[test]
fn a_part_set_back_is_a_lip_to_a_climber_under_it() {
    for back in [0.012, 0.1, 0.35] {
        for stick in [TOWARD, Stick::new(127, 127), Stick::new(-127, 127)] {
            let base = block(1, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(3.0, 3.0, FACE_Z + 2.0), climbable());
            let upper =
                block(2, Vec3::new(-3.0, 3.0, FACE_Z + back), Vec3::new(3.0, 6.0, FACE_Z + 2.0), climbable());
            let (mut sim, actor) = heroine(vec![floor(), base, upper], 0.0);
            grab(&mut sim, actor);
            for _ in 0..80 {
                step(&mut sim, actor, Buttons::NONE, stick);
            }
            let what = format!("{back} m back, {stick:?}: {}", feet(&sim, actor));
            assert!(climbing(&sim, actor), "{what}");
            let hold = sim.actor(actor).unwrap().controller.state.climb.unwrap();
            assert_ne!(hold.lip, Lip::Below, "{what}");
            let hands = feet(&sim, actor).y + 1.61;
            assert!(hands > 3.0 - CLIMB_TICK && hands < 3.0 + 0.01, "{what}");
        }
        let near = block(1, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(0.0, 6.0, FACE_Z + 2.0), climbable());
        let far =
            block(2, Vec3::new(0.0, 0.0, FACE_Z + back), Vec3::new(3.0, 6.0, FACE_Z + 2.0), climbable());
        let (mut sim, actor) = heroine(vec![floor(), near, far], -0.5);
        grab(&mut sim, actor);
        for _ in 0..40 {
            step(&mut sim, actor, Buttons::NONE, TOWARD);
        }
        let from = feet(&sim, actor).y;
        for _ in 0..80 {
            step(&mut sim, actor, Buttons::NONE, EAST);
        }
        assert!(climbing(&sim, actor), "beside one {back} m back: {}", feet(&sim, actor));
        for _ in 0..40 {
            step(&mut sim, actor, Buttons::NONE, TOWARD);
        }
        assert!(feet(&sim, actor).y > from + 0.9, "and on up beside it: {}", feet(&sim, actor));
    }
}

/// A grab over something that keeps her capsule off the face isn't held, whichever way the stick points.
#[test]
fn a_grab_across_something_lets_go_with_the_stick_held() {
    for stick in [Stick::CENTER, TOWARD, EAST, AWAY, Stick::new(127, 127)] {
        let before =
            block(2, Vec3::new(-3.0, 0.0, FACE_Z - 0.1), Vec3::new(3.0, 1.0, FACE_Z), Group::World.mask());
        let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable()), before], 0.0);
        step(&mut sim, actor, Buttons::JUMP, stick);
        step(&mut sim, actor, Buttons::NONE, stick);
        assert!(!climbing(&sim, actor), "{stick:?}: {}", feet(&sim, actor));
        assert!(feet(&sim, actor).y < 0.05, "{stick:?}: {}", feet(&sim, actor));
    }
}

#[test]
fn the_mantle_range_must_cover_the_last_climbing_hold() {
    let text = include_str!("../../../content/combat/player/player.moves.ron");
    let set = replay::player_moves().unwrap();
    for (field, value, replacement) in
        [("mantle_max_height", "2.0", "1.6"), ("mantle_min_height", "0.5", "1.8"), ("up_to", "2.0", "1.62")]
    {
        let tuned = text.replacen(&format!("{field}: {value}"), &format!("{field}: {replacement}"), 1);
        let error = replay::compile_document(&tuned, Some(&set)).expect_err("cannot top out").to_string();
        assert!(error.contains(field) && error.contains("tops out"), "{error}");
    }
}

#[test]
fn a_top_out_reaches_the_lip_across_tick_alignments_and_clock_rates() {
    for height in [4.0, 4.012, 4.024] {
        for speed in [500, 1000, 2000, 3000] {
            let (mut sim, actor) = heroine(vec![floor(), wall(height, climbable())], 0.0);
            grab(&mut sim, actor);
            sim.clock_mut(actor).unwrap().0.push_scale(sapphire_time::ScaleSource::Debug, speed).unwrap();
            for _ in 0..360 {
                let stick = if sim.stats().climb_top_outs == 0 { TOWARD } else { Stick::CENTER };
                sim.step(&act(actor, Buttons::NONE, stick));
            }
            let view = sim.actor(actor).unwrap();
            assert_eq!(sim.stats().climb_top_outs, 1, "at {height} m, {speed}‰");
            assert_eq!(view.controller.state.mode, GroundMode::Grounded);
            assert!((view.position.y - height).abs() < 0.01, "on the top: {}", view.position);
        }
    }
}

/// A press of jump while climbing lets go: she falls back to the floor, and stands there.
#[test]
fn a_press_lets_go_of_the_face() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 0.0);
    grab(&mut sim, actor);
    for _ in 0..60 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    assert!(feet(&sim, actor).y > 1.4);
    assert_eq!(step(&mut sim, actor, Buttons::JUMP, Stick::CENTER), 0, "a let-go casts nothing of a climb's");
    assert!(!climbing(&sim, actor), "it let go");
    assert!(!sim.actor(actor).unwrap().controller.state.events.jumped, "and didn't jump");
    for _ in 0..60 {
        sim.step(&TickActions::NEUTRAL);
    }
    let view = sim.actor(actor).unwrap();
    assert_eq!(view.controller.state.mode, GroundMode::Grounded);
    assert!(view.position.y.abs() < 1e-3, "on the floor: {}", view.position);
}

/// Climbing down onto the floor lets go there: her feet take it.
#[test]
fn climbing_down_to_the_floor_stands_on_it() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 0.0);
    grab(&mut sim, actor);
    for _ in 0..30 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    let mut released = false;
    for _ in 0..60 {
        let before = feet(&sim, actor);
        step(&mut sim, actor, Buttons::NONE, AWAY);
        if !released && !climbing(&sim, actor) {
            released = true;
            let after = feet(&sim, actor);
            assert!((before.y - after.y - CLIMB_SPEED / 60.0).abs() < 1e-4);
            assert!((after.z - before.z).abs() < 1e-5, "the descent spent the whole step");
        }
    }
    assert!(released);
    let view = sim.actor(actor).unwrap();
    assert!(!climbing(&sim, actor));
    assert_eq!(view.controller.state.mode, GroundMode::Grounded);
    assert!(view.position.y.abs() < 1e-3, "on the floor: {}", view.position);
}

/// The same wall in `World` alone, not tagged: the press looks and grabs nothing, and jumps.
#[test]
fn a_face_that_isnt_tagged_is_never_grabbed() {
    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, Group::World.mask())], 0.0);
    assert_eq!(step(&mut sim, actor, Buttons::JUMP, Stick::CENTER), 1, "the grab's ray, which finds nothing");
    let view = sim.actor(actor).unwrap();
    assert!(!climbing(&sim, actor));
    assert!(view.controller.state.events.jumped, "it jumped");
    // Pressed again at the top of the jump, beside the face, still nothing.
    for _ in 0..15 {
        sim.step(&TickActions::NEUTRAL);
    }
    step(&mut sim, actor, Buttons::JUMP, Stick::CENTER);
    assert!(!climbing(&sim, actor));
    assert_eq!(sim.stats().climbs_started, 0);
}

/// With half a second of stamina she lets go when it's spent and falls; she can't grab again in the air, but on
/// the floor it comes back whole and she can. With stamina off she hangs for ten seconds and holds on.
#[test]
fn staminas_end_lets_go_and_stamina_off_never_does() {
    let (mut sim, actor) = heroine_with(vec![floor(), wall(6.0, climbable())], 0.0, Some(0.5));
    grab(&mut sim, actor);
    for _ in 0..20 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
    }
    let mut held = 2 + 20;
    while climbing(&sim, actor) && held < 120 {
        step(&mut sim, actor, Buttons::NONE, Stick::CENTER);
        held += 1;
    }
    assert_eq!(held, 30, "half a second, then it let go");
    let spent = sim.actor(actor).unwrap().controller.state.stamina_spent;
    assert_eq!(spent.whole_ticks(), 30);
    step(&mut sim, actor, Buttons::JUMP, Stick::CENTER);
    assert!(!climbing(&sim, actor), "spent: no grab in the air");
    for _ in 0..60 {
        sim.step(&TickActions::NEUTRAL);
    }
    let view = sim.actor(actor).unwrap();
    assert_eq!(view.controller.state.mode, GroundMode::Grounded);
    assert_eq!(view.controller.state.stamina_spent.as_subticks(), 0, "back whole on the floor");
    step(&mut sim, actor, Buttons::JUMP, Stick::CENTER);
    assert!(climbing(&sim, actor), "and it grabs again");

    let (mut sim, actor) = heroine(vec![floor(), wall(6.0, climbable())], 0.0);
    grab(&mut sim, actor);
    for _ in 0..600 {
        step(&mut sim, actor, Buttons::NONE, Stick::CENTER);
    }
    assert!(climbing(&sim, actor), "stamina off: it never tires");
    assert_eq!(sim.actor(actor).unwrap().controller.state.stamina_spent.as_subticks(), 0);
}

/// A party won't swap its climber off a face: the press waits in its buffer, and the swap fires once she lets go.
#[test]
fn a_party_swaps_nobody_off_a_face() {
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(
        PhysicsWorld::new(vec![floor(), wall(6.0, climbable())], sim.body_capacity()).unwrap(),
    )
    .unwrap();
    let set = heroine_moves(Some(5.0));
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let at = Vec3::new(0.0, 0.0, FACE_Z - STANDS_OFF);
    let members = [0, 1].map(|_| {
        sim.spawn(ActorSpawn { position: at, yaw: 0.0, moves, controller, ..ActorSpawn::default() }).unwrap()
    });
    sim.form_party(&members, PartyTuning { swap_cooldown: 10, rest: 10 }).unwrap();
    for _ in 0..30 {
        sim.step(&TickActions::NEUTRAL);
    }
    let party = members[0];
    grab(&mut sim, party);
    for _ in 0..20 {
        step(&mut sim, party, Buttons::NONE, TOWARD);
    }
    step(&mut sim, party, Buttons::SWAP, TOWARD);
    for _ in 0..3 {
        step(&mut sim, party, Buttons::NONE, TOWARD);
    }
    assert_eq!(sim.stats().swaps, 0, "refused on the face");
    assert_eq!(sim.party().on_field(party), members[0]);
    assert!(climbing(&sim, members[0]));
    // Let go with the press still buffered: it fires as she falls.
    step(&mut sim, party, Buttons::JUMP, Stick::CENTER);
    sim.step(&TickActions::NEUTRAL);
    assert_eq!(sim.stats().swaps, 1, "fired once she let go");
    let coming = sim.party().on_field(party);
    assert_eq!(coming, members[1]);
    let state = sim.actor(coming).unwrap().controller.state;
    assert_eq!((state.traversal, state.climb), (TraversalMode::None, None), "she came in off the face");
    // The stamina spent is each one's own: the one coming in hasn't climbed, and the one who did keeps hers.
    assert_eq!(state.stamina_spent.as_subticks(), 0, "the newcomer's own stamina");
    let left = sim.actor(members[0]).unwrap().controller.state.stamina_spent;
    assert!(left.whole_ticks() >= 20, "the climber's spent stays hers: {left:?}");
}

/// A swap pressed as the climber tops out waits for the top-out's mantle to end, and the mantle stands her on
/// the top, rather than the newcomer coming in where she hung and falling.
#[test]
fn a_swap_waits_for_a_top_out() {
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(
        PhysicsWorld::new(vec![floor(), wall(3.0, climbable())], sim.body_capacity()).unwrap(),
    )
    .unwrap();
    let set = replay::player_moves().unwrap();
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let at = Vec3::new(0.0, 0.0, FACE_Z - STANDS_OFF);
    let members = [0, 1].map(|_| {
        sim.spawn(ActorSpawn { position: at, yaw: 0.0, moves, controller, ..ActorSpawn::default() }).unwrap()
    });
    sim.form_party(&members, PartyTuning { swap_cooldown: 10, rest: 10 }).unwrap();
    for _ in 0..30 {
        sim.step(&TickActions::NEUTRAL);
    }
    let party = members[0];
    grab(&mut sim, party);
    for _ in 0..200 {
        step(&mut sim, party, Buttons::NONE, TOWARD);
        if sim.stats().climb_top_outs == 1 {
            break;
        }
    }
    assert_eq!(sim.stats().climb_top_outs, 1, "it topped out");
    // The press lands on the first tick of the mantle, with the climb let go of.
    step(&mut sim, party, Buttons::SWAP, Stick::CENTER);
    for _ in 0..80 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert_eq!(sim.stats().swaps, 0, "the press waited out the mantle, and its buffer ran out");
    assert_eq!(sim.party().on_field(party), members[0]);
    let view = sim.actor(members[0]).unwrap();
    assert!((view.position.y - 3.0).abs() < 0.01, "on the top: {}", view.position);
    assert_eq!(view.controller.state.mode, GroundMode::Grounded);
}

/// A climber defeated on the face lets go as her defeat plays out, and the swap the defeat forces comes once
/// that has played out, no later than a tick after, with the newcomer off the face.
#[test]
fn a_defeat_on_a_face_forces_its_swap_off_the_face() {
    let mut sim = Simulation::new(SimConfig { max_actors: 8, ..SimConfig::default() });
    sim.set_physics_world(
        PhysicsWorld::new(vec![floor(), wall(6.0, climbable())], sim.body_capacity()).unwrap(),
    )
    .unwrap();
    let text = include_str!("../../../content/combat/player/player.moves.ron");
    let frail = text.replacen("health: 300,", "health: 1,", 1);
    assert_ne!(frail, text, "the heroine's health is where it was");
    let running = replay::player_moves().unwrap();
    let set = replay::compile_document(&frail, Some(&running)).unwrap().set;
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let at = Vec3::new(0.0, 0.0, FACE_Z - STANDS_OFF);
    let members = [0, 1].map(|_| {
        sim.spawn(ActorSpawn { position: at, yaw: 0.0, moves, controller, ..ActorSpawn::default() }).unwrap()
    });
    let behind = Vec3::new(0.0, 0.0, FACE_Z - HOLDS_AT - 1.2);
    let opponent_moves = Some(sim.add_move_set(replay::test_moves().unwrap()));
    let opponent = sim
        .spawn(ActorSpawn {
            position: behind,
            yaw: 0.0,
            moves: opponent_moves,
            controller,
            ..ActorSpawn::default()
        })
        .unwrap();
    sim.form_party(&members, PartyTuning { swap_cooldown: 10, rest: 10 }).unwrap();
    for _ in 0..30 {
        sim.step(&TickActions::NEUTRAL);
    }
    let party = members[0];
    grab(&mut sim, party);
    let mut defeated = None;
    for tick in 0..200 {
        let buttons = if tick % 20 == 0 { Buttons::LIGHT } else { Buttons::NONE };
        let on_face = climbing(&sim, party);
        sim.step(&act(opponent, buttons, Stick::CENTER));
        if sim.actor(party).unwrap().fighter.is_defeated() {
            assert!(on_face, "she was on the face when the blow fell");
            defeated = Some(tick);
            break;
        }
    }
    defeated.expect("the blow defeated her");
    // Her defeat's reaction is a move, which starts on the next step: it plays out when it has run and ended.
    let (mut ran, mut played_out) = (false, None);
    for tick in 0..400 {
        let view = sim.actor(party).unwrap();
        if sim.stats().swaps == 1 {
            let played_out = played_out.expect("its defeat played out first");
            assert!(tick <= played_out + 1, "the swap came at {tick}, its defeat out at {played_out}");
            let coming = sim.party().on_field(party);
            assert_eq!(coming, members[1]);
            let state = sim.actor(coming).unwrap().controller.state;
            assert_eq!((state.traversal, state.climb), (TraversalMode::None, None), "off the face");
            return;
        }
        ran |= view.moves.current.is_some();
        if ran && played_out.is_none() && view.moves.current.is_none() {
            assert_eq!(view.controller.state.climb, None, "her defeat let go of the face");
            played_out = Some(tick);
        }
        if ran {
            assert_eq!(view.controller.state.climb, None, "a move lets go of the face");
        }
        sim.step(&TickActions::NEUTRAL);
    }
    panic!("no forced swap");
}

/// At the top of a 3 m face, along it into the corner of a 6 m wing (A16c's review): the lip she reached on the
/// short face isn't the wing's, so once the turn has carried her onto the wing the stick up climbs it, rather
/// than asking for a top-out that finds no ledge and hanging there refused.
#[test]
fn a_lip_reached_before_a_corner_is_left_on_the_face_it_was_reached() {
    let (mut sim, actor) = heroine(vec![floor(), wall(3.0, climbable()), wing()], 1.5);
    grab(&mut sim, actor);
    let mut reached = false;
    for _ in 0..200 {
        step(&mut sim, actor, Buttons::NONE, TOWARD);
        if sim.actor(actor).unwrap().controller.state.climb.expect("climbing").lip == Lip::Reached {
            reached = true;
            break;
        }
    }
    assert!(reached, "its hands reached the short face's lip");
    let lip = feet(&sim, actor).y;
    turn_corner(&mut sim, actor, EAST);
    assert!((normal(&sim, actor) - Vec3::NEG_X).length() < 1e-5, "onto the wing");
    step(&mut sim, actor, Buttons::NONE, Stick::CENTER);
    for _ in 0..60 {
        // Into the wing, which she faces east, is up it.
        step(&mut sim, actor, Buttons::NONE, EAST);
    }
    let hold = sim.actor(actor).unwrap().controller.state.climb.expect("still on the wing");
    assert_eq!(hold.lip, Lip::Below, "below the wing's top");
    assert_eq!(sim.stats().climb_top_outs, 0);
    assert!(
        feet(&sim, actor).y > lip + 0.5,
        "it climbed the wing past the short face's lip: {}",
        feet(&sim, actor)
    );
}
