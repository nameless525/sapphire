//! Mantles and vaults (M6 A15), on the heroine's moves: a press of jump in front of a ledge of 0.5 to 2 m, within
//! 45° of the facing, starts a mantle that stands the character on its top; at a run in front of a low obstacle
//! with ground beyond, a vault over it. No room, too steep an approach, too tall or too low a ledge, and the press
//! jumps. The same ledge reached at half and twice the clock's speed ends in the same place.

use sapphire_body_pose::GroundHit;
use sapphire_core::Name;
use sapphire_gameplay::body;
use sapphire_gameplay::traversal::{self, LedgeKind, ProbeCast, Refused};
use sapphire_gameplay::{
    ActorActions, ActorId, ActorSpawn, Buttons, GroundMode, SimConfig, Simulation, Stick, TickActions,
    WarpTarget, actor_body, replay,
};
use sapphire_math::{Vec3, det};
use sapphire_moves::{ControllerProfile, GrabDef, MoveSetDocument};
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_time::ScaleSource;

/// Where the ledge's face is: a block from z 1 on, across x −3 to 3, facing −Z toward the character.
const FACE_Z: f32 = 1.0;
/// How far from the face the character's axis stands before it presses: 0.15 m clear of its capsule.
const STANDS_OFF: f32 = 0.45;

fn block(id: u32, min: Vec3, max: Vec3) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: (max - min) * 0.5 }),
        pose: Pose::at((min + max) * 0.5),
        memberships: Group::World.mask(),
    }
}

fn floor() -> StaticCollider {
    block(0, Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0))
}

/// A ledge `height` tall and 2 m deep, its face at [`FACE_Z`].
fn ledge(height: f32) -> StaticCollider {
    block(1, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(3.0, height, FACE_Z + 2.0))
}

/// The heroine on her moves and movement, at `at` facing `yaw`, on `statics`.
fn heroine(statics: Vec<StaticCollider>, at: Vec3, yaw: f32) -> (Simulation, ActorId) {
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(PhysicsWorld::new(statics, sim.body_capacity()).unwrap()).unwrap();
    let set = replay::player_moves().unwrap();
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let id = sim.spawn(ActorSpawn { position: at, yaw, moves, controller, ..ActorSpawn::default() }).unwrap();
    // A spawn starts in the air: its first ticks find the floor.
    for _ in 0..10 {
        sim.step(&TickActions::NEUTRAL);
    }
    (sim, id)
}

fn act(actor: ActorId, buttons: Buttons, stick: Stick) -> TickActions {
    let mut actions = TickActions::NEUTRAL;
    actions.set(actor, ActorActions { buttons, stick }).unwrap();
    actions
}

/// Presses jump standing still, then lets 90 ticks go by: long enough for either mantle and a landing.
fn press_and_wait(sim: &mut Simulation, actor: ActorId) {
    sim.step(&act(actor, Buttons::JUMP, Stick::CENTER));
    for _ in 0..90 {
        sim.step(&TickActions::NEUTRAL);
    }
}

/// Stands the heroine before a ledge at an approach of `degrees` off its face's normal, the ray along her facing
/// meeting the face at x 0.
fn before(height: f32, degrees: f32) -> (Simulation, ActorId) {
    let yaw = degrees.to_radians();
    let back = det::direction_from_yaw(yaw) * (STANDS_OFF / det::cos(yaw));
    heroine(vec![floor(), ledge(height)], Vec3::new(0.0, 0.0, FACE_Z) - back, yaw)
}

fn feet(sim: &Simulation, actor: ActorId) -> Vec3 {
    sim.actor(actor).unwrap().position
}

/// Every ledge from 0.5 to 2 m, a station on each limit included, at every approach within 45° of the face's
/// normal either way: the press mantles, and she stands on the top, past its edge.
#[test]
fn a_ledge_of_half_a_metre_to_two_is_mantled_within_45_degrees() {
    for height in [0.5, 0.75, 1.0, 1.25, 1.3, 1.5, 1.75, 2.0] {
        for degrees in [0.0, 15.0, -30.0, 45.0, -45.0] {
            let (mut sim, actor) = before(height, degrees);
            press_and_wait(&mut sim, actor);
            let at = feet(&sim, actor);
            let view = sim.actor(actor).unwrap();
            let what = format!("{height} m at {degrees}°: feet at {at}");
            assert_eq!(sim.stats().mantles_started, 1, "{what}");
            assert!((at.y - height).abs() < 0.01, "on the top: {what}");
            assert!(at.z > FACE_Z + 0.3, "past the edge: {what}");
            assert_eq!(view.controller.state.mode, GroundMode::Grounded, "{what}");
            assert!(sim.stats().ledge_casts <= 4, "a mantle's probe is four casts: {what}");
        }
    }
}

/// Somebody who's held (M7 I6) gets neither onto a ledge nor up a face, and the same press does either once they're
/// free.
#[test]
fn a_press_while_somebody_has_hold_of_her_goes_nowhere() {
    let face = StaticCollider { memberships: Group::World | Group::Climbable, ..ledge(6.0) };
    for (ahead, caught) in [(ledge(1.0), true), (ledge(1.0), false), (face.clone(), true), (face, false)] {
        let at = Vec3::Z * (FACE_Z - STANDS_OFF);
        let (mut sim, actor) = heroine(vec![floor(), ahead], at, 0.0);
        let text = include_str!("../../sapphire_moves/test_content/slice.moves.ron");
        let mut document = MoveSetDocument::parse(text).expect("parses");
        let seize = include_str!("../../sapphire_moves/test_content/seize.moves.ron");
        document.moves.extend(MoveSetDocument::parse(seize).expect("parses").moves);
        let moves = sim.add_move_set(document.compile().expect("compiles"));
        let [catches, holds, lets_go] = ["seize", "seize_hold", "seize_lost"].map(Name::new);
        let row =
            GrabDef { catches, holds, lets_go, ticks: 90, reach: 1.1, past: 1.4, press: 15, spares: 120 };
        sim.set_grabs(moves, vec![row]).expect("it has the moves");
        // Behind her, out of her way.
        let position = at - Vec3::Z;
        let foe = sim.spawn(ActorSpawn { position, moves: Some(moves), ..ActorSpawn::default() }).unwrap();
        assert!(!caught || sim.force_move(foe, catches));
        for _ in 0..20 {
            sim.step(&TickActions::NEUTRAL);
        }
        let held = |sim: &Simulation| sim.actor(foe).unwrap().seizes.map(|seizes| seizes.whom);
        let started = |sim: &Simulation| sim.stats().mantles_started + sim.stats().climbs_started;
        assert_eq!(held(&sim), caught.then_some(actor));
        sim.step(&act(actor, Buttons::JUMP, Stick::CENTER));
        assert_eq!(started(&sim), u64::from(!caught), "in the step of the press");
        if caught {
            for _ in 0..90 {
                sim.step(&TickActions::NEUTRAL);
            }
            assert_eq!((held(&sim), started(&sim)), (None, 0), "and it isn't kept for when its time is up");
            sim.step(&act(actor, Buttons::JUMP, Stick::CENTER));
            assert_eq!(started(&sim), 1, "free, she goes up");
        }
    }
}

/// Past 45°, under the lowest ledge, over the highest or with no room above the top, the press jumps: she
/// comes back down to the floor in front of it, or onto the step.
#[test]
fn a_press_with_nothing_to_mantle_jumps() {
    let slab = |height: f32| {
        block(2, Vec3::new(-3.0, height + 1.2, FACE_Z), Vec3::new(3.0, height + 1.5, FACE_Z + 2.0))
    };
    let cases: [(&str, Vec<StaticCollider>, f32); 5] = [
        ("too steep an approach", vec![floor(), ledge(1.0)], 50.0),
        ("a step, which the feet take", vec![floor(), ledge(0.3)], 0.0),
        ("a ledge over the highest", vec![floor(), ledge(2.3)], 0.0),
        ("no room over the top", vec![floor(), ledge(1.0), slab(1.0)], 0.0),
        ("nothing in reach", vec![floor()], 0.0),
    ];
    for (what, statics, degrees) in cases {
        let yaw = f32::to_radians(degrees);
        let back = det::direction_from_yaw(yaw) * (STANDS_OFF / det::cos(yaw));
        let (mut sim, actor) = heroine(statics, Vec3::new(0.0, 0.0, FACE_Z) - back, yaw);
        sim.step(&act(actor, Buttons::JUMP, Stick::CENTER));
        assert!(sim.actor(actor).unwrap().controller.state.events.jumped, "{what}: it jumped");
        for _ in 0..90 {
            sim.step(&TickActions::NEUTRAL);
        }
        assert_eq!((sim.stats().mantles_started, sim.stats().ledges_refused), (0, 1), "{what}");
        assert!(feet(&sim, actor).y < 0.31, "{what}: {}", feet(&sim, actor));
    }
}

/// How high the heroine's vault lifts her root: what the probe asks room for over her at a run.
const VAULT_APEX: f32 = 1.3;
/// A run along the facing, past half way from walking to running speed.
const RUNNING: f32 = 6.0;

/// Asks the probe about `statics` with the heroine before them at `degrees`, moving at `speed` along her facing,
/// on `profile`: what it found and how many casts it made. The traced probe (M6 A20), run where the world's stats
/// don't count it, finds the same, and tells of each cast.
fn probe_before(
    statics: Vec<StaticCollider>,
    degrees: f32,
    speed: f32,
    profile: &ControllerProfile,
) -> (Result<traversal::Ledge, Refused>, u32) {
    let (found, casts, traced) = traced_probe_before(statics, degrees, speed, profile);
    assert_eq!(traced.len() as u32, casts, "one traced cast a counted one: {traced:?}");
    (found, casts)
}

/// [`probe_before`], with the casts the traced probe told of.
fn traced_probe_before(
    statics: Vec<StaticCollider>,
    degrees: f32,
    speed: f32,
    profile: &ControllerProfile,
) -> (Result<traversal::Ledge, Refused>, u32, Vec<ProbeCast>) {
    let resolved = sapphire_gameplay::ResolvedProfile::new(profile).unwrap();
    let yaw = f32::to_radians(degrees);
    let back = det::direction_from_yaw(yaw) * (STANDS_OFF / det::cos(yaw));
    let (sim, actor) = heroine(statics, Vec3::new(0.0, 0.0, FACE_Z) - back, yaw);
    let view = sim.actor(actor).unwrap();
    let mut casts = 0;
    let found = traversal::probe(
        sim.physics(),
        actor_body(actor),
        view.position,
        view.yaw,
        det::direction_from_yaw(yaw) * speed,
        &resolved,
        Some(VAULT_APEX),
        &mut casts,
    );
    let counted = sim.physics().take_stats();
    let (mut traced, mut traced_casts) = (Vec::new(), 0);
    let again = sim.physics().uncounted_for_presentation(|world| {
        traversal::probe_traced(
            world,
            actor_body(actor),
            view.position,
            view.yaw,
            det::direction_from_yaw(yaw) * speed,
            &resolved,
            Some(VAULT_APEX),
            &mut traced_casts,
            &mut |cast| traced.push(cast),
        )
    });
    assert_eq!(traced.len(), casts as usize);
    assert_eq!((again, traced_casts), (found, casts), "the traced probe finds what the probe does");
    assert!(counted.ray_casts + counted.shape_casts > 0, "the probe's casts are counted");
    let uncounted = sim.physics().take_stats();
    assert_eq!(uncounted.ray_casts + uncounted.shape_casts, 0, "and the traced one's aren't");
    (found, casts, traced)
}

/// The traced probe tells of each cast as it made it: before a 1 m ledge, the face ray meeting the face, the top ray
/// meeting the top 1 m up, and the capsule's two casts, up and over, both with room; under a ceiling, the rise
/// without.
#[test]
fn a_traced_probe_tells_of_each_cast() {
    let profile = ControllerProfile::default();
    let (found, _, traced) = traced_probe_before(vec![floor(), ledge(1.0)], 0.0, 0.0, &profile);
    assert_eq!(found.map(|ledge| ledge.kind), Ok(LedgeKind::Mantle));
    let [face, top, rise, over] = traced[..] else { panic!("four casts: {traced:?}") };
    assert!(matches!(face, ProbeCast::Ray { hit: Some(at), .. } if (at.z - FACE_Z).abs() < 1e-3), "{face:?}");
    let down = matches!(top, ProbeCast::Ray { hit: Some(at), direction, .. }
        if (at.y - 1.0).abs() < 1e-3 && direction == Vec3::NEG_Y);
    assert!(down, "{top:?}");
    assert!(matches!(rise, ProbeCast::Capsule { direction: Vec3::Y, clear: true, .. }), "{rise:?}");
    assert!(matches!(over, ProbeCast::Capsule { lift, clear: true, .. } if lift.y > 1.0), "{over:?}");

    let (_, _, traced) = traced_probe_before(vec![floor(), ledge(1.0), ceiling(2.4)], 0.0, 0.0, &profile);
    assert!(matches!(traced[..], [_, _, ProbeCast::Capsule { clear: false, .. }]), "{traced:?}");
}

/// A slab over everything, its underside `height` up: a ceiling over the character as much as the top.
fn ceiling(height: f32) -> StaticCollider {
    block(3, Vec3::new(-10.0, height, -10.0), Vec3::new(10.0, height + 0.3, 10.0))
}

/// A wall `height` tall and `depth` deep, its face at [`FACE_Z`], with the floor beyond it.
fn wall(height: f32, depth: f32) -> StaticCollider {
    block(1, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(3.0, height, FACE_Z + depth))
}

/// A probe case: what it is, the scenery, the approach in degrees or the speed, what the probe says and its casts.
type ProbeCase = (&'static str, Vec<StaticCollider>, f32, Result<LedgeKind, Refused>, u32);

/// The probe says why it refused: no room to go in is the slab over the top, no room to rise a ceiling over
/// the character (refused at the third cast, before any crossing), and the others what they are.
#[test]
fn the_probe_says_why() {
    let profile = ControllerProfile::default();
    let slab = block(2, Vec3::new(-3.0, 2.2, FACE_Z), Vec3::new(3.0, 2.5, FACE_Z + 2.0));
    let cases: [ProbeCase; 6] = [
        ("a ledge", vec![floor(), ledge(1.0)], 0.0, Ok(LedgeKind::Mantle), 4),
        ("a slab over the top", vec![floor(), ledge(1.0), slab], 0.0, Err(Refused::NoRoom), 4),
        ("a ceiling over her", vec![floor(), ledge(1.0), ceiling(2.4)], 0.0, Err(Refused::NoRoom), 3),
        ("too steep an approach", vec![floor(), ledge(1.0)], 50.0, Err(Refused::Approach), 1),
        ("too tall", vec![floor(), ledge(2.5)], 0.0, Err(Refused::Height), 2),
        ("nothing", vec![floor()], 0.0, Err(Refused::NoFace), 1),
    ];
    for (what, statics, degrees, expected, casts) in cases {
        let (found, made) = probe_before(statics, degrees, 0.0, &profile);
        assert_eq!((found.map(|ledge| ledge.kind), made), (expected, casts), "{what}");
    }
}

/// At a run, an obstacle a vault's depth deep is vaulted and one deeper is mantled, the far ray looking where
/// the capsule's near side would land; under a ceiling too low for the vault's arc the run is refused for
/// want of room, though a walk up to the same wall mantles it.
#[test]
fn a_vault_asks_for_the_ground_past_its_depth_and_room_over_its_arc() {
    let profile = ControllerProfile::default();
    let low = || vec![floor(), wall(0.5, 0.4), ceiling(2.4)];
    let cases: [ProbeCase; 5] = [
        ("0.4 m deep at a run", vec![floor(), wall(1.0, 0.4)], RUNNING, Ok(LedgeKind::Vault), 7),
        ("0.8 m deep at a run", vec![floor(), wall(1.0, 0.8)], RUNNING, Ok(LedgeKind::Vault), 7),
        ("1 m deep at a run", vec![floor(), wall(1.0, 1.0)], RUNNING, Ok(LedgeKind::Mantle), 7),
        ("under a ceiling at a run", low(), RUNNING, Err(Refused::NoRoom), 3),
        ("under a ceiling at a walk", low(), 0.0, Ok(LedgeKind::Mantle), 4),
    ];
    for (what, statics, speed, expected, casts) in cases {
        let (found, made) = probe_before(statics, 0.0, speed, &profile);
        assert_eq!((found.map(|ledge| ledge.kind), made), (expected, casts), "{what}");
        if let Some(ledge) = found.ok().filter(|ledge| ledge.kind == LedgeKind::Vault) {
            assert!(ledge.target.y.abs() < 1e-3, "{what}: lands on the floor, at {}", ledge.target);
        }
    }
}

#[test]
fn a_vault_needs_no_standing_room_on_the_wall_and_includes_the_depth_limit() {
    let profile = ControllerProfile::default();
    for depth in [0.2, 0.36, 0.38, 0.84, 0.85, 0.87] {
        let course = || vec![floor(), wall(1.0, depth)];
        let (running, _) = probe_before(course(), 0.0, RUNNING, &profile);
        let (walking, _) = probe_before(course(), 0.0, 0.0, &profile);
        let kind = if depth <= 0.85 { LedgeKind::Vault } else { LedgeKind::Mantle };
        assert_eq!(running.map(|ledge| ledge.kind), Ok(kind), "running at {depth}");
        let walk = if depth < 0.37 { Err(Refused::Height) } else { Ok(LedgeKind::Mantle) };
        assert_eq!(walking.map(|ledge| ledge.kind), walk, "walking at {depth}");
    }
}

#[test]
fn check_the_landing_axis_and_the_whole_descent_even_when_the_depth_ray_found_ground() {
    let profile = ControllerProfile::default();
    let course =
        |depth, end| vec![block(0, Vec3::splat(-5.0), Vec3::new(5.0, 0.0, FACE_Z + end)), wall(1.0, depth)];
    let far = |start, y| block(2, Vec3::new(-5.0, -5.0, FACE_Z + start), Vec3::new(5.0, y, 5.0));
    for angle in [0.0, 30.0] {
        for (end, next, height) in [(0.9, 0.9, -4.0), (1.15, 1.19, 0.0)] {
            for depth in [0.2, 0.4] {
                let mut blocks = course(depth, end);
                blocks.push(far(next, height));
                let (found, made) = probe_before(blocks, angle, RUNNING, &profile);
                if depth < 0.37 {
                    assert_eq!(found, Err(Refused::Height));
                } else {
                    assert_eq!(found.map(|ledge| ledge.kind), Ok(LedgeKind::Mantle));
                    assert_eq!(made, 8);
                }
            }
        }
    }
    let mut step = course(0.4, 0.9);
    step.push(far(0.9, -0.1));
    let (found, _) = probe_before(step, 0.0, RUNNING, &profile);
    let ledge = found.unwrap();
    assert_eq!(ledge.kind, LedgeKind::Vault);
    assert!((ledge.target.y + 0.1).abs() < 1e-4);

    // A low block misses the axis and the crossing but catches the descending capsule.
    let side = block(2, Vec3::new(0.15, 0.0, FACE_Z + 1.1), Vec3::new(0.5, 0.5, FACE_Z + 1.3));
    let (found, _, trace) = traced_probe_before(vec![floor(), wall(1.0, 0.4), side], 0.0, RUNNING, &profile);
    assert_eq!(found, Err(Refused::NoRoom));
    assert!(
        matches!(trace.last(), Some(ProbeCast::Capsule { direction, clear: false, .. }) if direction.y < -0.99)
    );
}

/// The ground past a wall may slope either way: the capsule comes down onto it, touching beside its axis.
#[test]
fn a_vault_lands_on_sloping_ground() {
    let profile = ControllerProfile::default();
    let back = FACE_Z + 0.4;
    for degrees in [0.0_f32, 10.0, 20.0, -10.0, -20.0, -30.0] {
        let turn = det::quat_from_axis_angle(Vec3::X, degrees.to_radians());
        let half = Vec3::new(5.0, 1.0, 5.0);
        let slope = StaticCollider {
            id: ColliderId(2),
            shape: StaticShape::Convex(Shape::Box { half_extents: half }),
            pose: Pose::new(Vec3::new(0.0, 0.0, back) + turn * Vec3::new(0.0, -half.y, half.z), turn),
            memberships: Group::World.mask(),
        };
        let level = block(0, Vec3::splat(-5.0), Vec3::new(5.0, 0.0, back));
        let (found, _) = probe_before(vec![level, wall(1.0, 0.4), slope], 0.0, RUNNING, &profile);
        assert_eq!(found.map(|ledge| ledge.kind), Ok(LedgeKind::Vault), "falling {degrees} degrees");
    }
}

/// A kerb the capsule comes down beside is a step to stand by; one higher than a step is in the way.
#[test]
fn a_vault_lands_beside_a_kerb() {
    let profile = ControllerProfile::default();
    for (kerb, found) in [
        (0.05, Ok(LedgeKind::Vault)),
        (profile.step_height - 0.02, Ok(LedgeKind::Vault)),
        (0.5, Err(Refused::NoRoom)),
    ] {
        for from in [1.2, 1.25, 1.3] {
            let step = block(2, Vec3::new(-5.0, 0.0, FACE_Z + from), Vec3::new(5.0, kerb, 5.0));
            let (ledge, _) = probe_before(vec![floor(), wall(1.0, 0.4), step], 0.0, RUNNING, &profile);
            assert_eq!(ledge.map(|ledge| ledge.kind), found, "{kerb} m high, {from} m past the face");
        }
    }
}

/// A profile whose step is higher than its lowest mantle: a ledge within the step, the slack included, is
/// stepped and never mantled, and one just past it is mantled (A14's rule, held on the slack's side).
#[test]
fn a_ledge_the_feet_step_onto_is_never_mantled() {
    let profile = ControllerProfile { step_height: 0.6, ..ControllerProfile::default() };
    assert!(profile.step_height >= profile.mantle_min_height);
    let cases = [(0.6, Err(Refused::Height)), (0.605, Err(Refused::Height)), (0.65, Ok(LedgeKind::Mantle))];
    for (height, expected) in cases {
        let (found, _) = probe_before(vec![floor(), ledge(height)], 0.0, 0.0, &profile);
        assert_eq!(found.map(|ledge| ledge.kind), expected, "{height} m");
    }
}

/// An attack's turn and travel from where the heroine stands: 40 ticks after a press of light.
fn attack(sim: &mut Simulation, actor: ActorId) -> (Vec3, f32) {
    let (at, yaw) = (feet(sim, actor), sim.actor(actor).unwrap().yaw);
    sim.step(&act(actor, Buttons::LIGHT, Stick::CENTER));
    for _ in 0..40 {
        sim.step(&TickActions::NEUTRAL);
    }
    let view = sim.actor(actor).unwrap();
    (view.position - at, view.yaw - yaw)
}

/// A mantle's aim is its own: after one, with no soft lock, an attack turns and moves as it would with no
/// mantle before it, nothing pulling it back toward the ledge.
#[test]
fn an_attack_after_a_mantle_warps_toward_nothing() {
    let (mut plain, actor) = heroine(vec![floor()], Vec3::ZERO, std::f32::consts::FRAC_PI_2);
    let (expected, unturned) = attack(&mut plain, actor);
    assert!(unturned.abs() < 1e-4);

    let (mut sim, actor) = before(1.0, 0.0);
    press_and_wait(&mut sim, actor);
    assert_eq!(sim.stats().mantles_started, 1);
    // Off east along the top, away from the point the mantle aimed at, then still.
    for _ in 0..12 {
        sim.step(&act(actor, Buttons::NONE, Stick::new(127, 0)));
    }
    for _ in 0..30 {
        sim.step(&TickActions::NEUTRAL);
    }
    let yaw = sim.actor(actor).unwrap().yaw;
    assert!(det::wrap_angle(yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "she faces east: {yaw}");
    let (moved, turned) = attack(&mut sim, actor);
    assert!(turned.abs() < 1e-4, "the attack turned {turned} rad");
    assert!(
        (moved - expected).length() < 1e-3,
        "the attack moved {moved}, against {expected} with no mantle"
    );
}

/// A warp window's rise stops at its `max_rise`: `mantle_low` aimed 5 m over its start rises by its table
/// and the window's 0.6 m, no more.
#[test]
fn a_warp_rises_no_further_than_its_max_rise() {
    let (mut sim, actor) = heroine(vec![floor()], Vec3::ZERO, 0.0);
    assert!(sim.set_warp_target(actor, WarpTarget::Point(Vec3::new(0.0, 5.0, 0.6))));
    assert!(sim.force_move(actor, Name::new("mantle_low")));
    let mut highest = 0.0_f32;
    for _ in 0..40 {
        sim.step(&TickActions::NEUTRAL);
        highest = highest.max(feet(&sim, actor).y);
    }
    // The table's own rise is 1.05 m.
    assert!((highest - 1.65).abs() < 1e-3, "it rose to {highest}");
}

/// The same ledge at half, normal and twice the clock's speed: each reaches the same place, to the millimetre.
#[test]
fn a_mantle_reaches_the_same_place_at_half_and_twice_the_speed() {
    for height in [0.5, 1.0, 1.5, 2.0] {
        let ends = [500, 1000, 2000].map(|per_mille| {
            let (mut sim, actor) = before(height, 20.0);
            sim.clock_mut(actor).unwrap().0.push_scale(ScaleSource::Debug, per_mille).unwrap();
            // A slower clock plays the same mantle over more steps.
            sim.step(&act(actor, Buttons::JUMP, Stick::CENTER));
            for _ in 0..200 {
                sim.step(&TickActions::NEUTRAL);
            }
            assert_eq!(sim.stats().mantles_started, 1, "{height} m at {per_mille}‰");
            (per_mille, feet(&sim, actor))
        });
        let [half, (_, normal), double] = ends;
        for (per_mille, end) in [half, double] {
            let apart = (end - normal).length();
            assert!(apart < 1e-3, "{height} m at {per_mille}‰: {end} against {normal} at 1000‰");
        }
    }
}

/// At a run, a 1 m wall 0.4 m deep with the floor beyond is vaulted, onto the floor on its far side; walking up
/// to it, the press mantles onto it instead.
#[test]
fn a_run_vaults_a_low_wall_and_a_walk_mantles_it() {
    let wall = || block(1, Vec3::new(-3.0, 0.0, FACE_Z), Vec3::new(3.0, 1.0, FACE_Z + 0.4));
    for (stick, vaults) in [(Stick::new(0, 127), true), (Stick::new(0, 64), false)] {
        let (mut sim, actor) = heroine(vec![floor(), wall()], Vec3::new(0.0, 0.0, FACE_Z - 8.0), 0.0);
        let mut pressed = false;
        for _ in 0..400 {
            let near = feet(&sim, actor).z > FACE_Z - 0.75;
            let buttons = if near && !pressed { Buttons::JUMP } else { Buttons::NONE };
            pressed |= near;
            sim.step(&act(actor, buttons, if pressed { Stick::CENTER } else { stick }));
        }
        let at = feet(&sim, actor);
        let stats = sim.stats();
        if vaults {
            assert_eq!((stats.vaults_started, stats.mantles_started), (1, 0), "{stats:?}");
            // The whole capsule past the wall's back, not on its edge.
            assert!(at.z > FACE_Z + 0.4 + 0.3 && at.y.abs() < 1e-3, "over it, on the floor: {at}");
            assert!(stats.ledge_casts == 7, "a vault's probe is seven casts");
        } else {
            assert_eq!((stats.vaults_started, stats.mantles_started), (0, 1), "{stats:?}");
        }
    }
}

/// A vault that comes down on the edge of a kerb with the stick still held: she slides off it or is on top,
/// and goes on over the kerb, wherever its edge is.
#[test]
fn a_vault_onto_a_kerbs_edge_goes_on_with_the_stick_held() {
    let forward = Stick::new(0, 127);
    for kerb in [0.1, 0.2, 0.28] {
        for from in 115..140 {
            let edge = FACE_Z + from as f32 / 100.0;
            let step = block(2, Vec3::new(-5.0, 0.0, edge), Vec3::new(5.0, kerb, 30.0));
            let statics = vec![floor(), wall(1.0, 0.4), step];
            let (mut sim, actor) = heroine(statics, Vec3::new(0.0, 0.0, FACE_Z - 3.0), 0.0);
            let mut pressed = false;
            for _ in 0..180 {
                let near = feet(&sim, actor).z > FACE_Z - 0.75;
                let buttons = if near && !pressed { Buttons::JUMP } else { Buttons::NONE };
                pressed |= near;
                sim.step(&act(actor, buttons, forward));
            }
            let at = feet(&sim, actor);
            assert_eq!(sim.stats().vaults_started, 1, "{kerb} m high, {from} cm past the face");
            assert!(at.z > edge + 1.0, "{kerb} m high, {from} cm past the face: stopped at {at}");
        }
    }
}

/// At any approach within 45° of square, a mantle's hands hold its ledge's edge (M6 A18): the points presentation
/// reaches for are along the face, either side of where the probe met it, a little onto the top and over it, for
/// as long as the clip holds them. The face's own normal places them, not the heading she pressed along.
#[test]
fn a_mantles_hands_hold_the_edge_at_an_oblique_approach() {
    let (across, onto, over) = body::MANTLE_WRISTS;
    for height in [0.75, 1.5, 2.0] {
        for degrees in [0.0, 30.0, -45.0, 45.0] {
            let (mut sim, actor) = before(height, degrees);
            sim.step(&act(actor, Buttons::JUMP, Stick::CENTER));
            let mut held = 0;
            for _ in 0..60 {
                let view = sim.actor(actor).unwrap();
                if let Some(aim) = body::hands_aim(&view) {
                    let [left, right] = aim.points(|from, direction, reach| {
                        let hit =
                            sim.physics().cast_ray(from, direction, reach, &traversal::ledge_filter())?;
                        (hit.distance > 0.0).then_some(GroundHit { point: hit.point, normal: hit.normal })
                    });
                    let what = format!("{height} m at {degrees}°, tick {held}: {left} and {right}");
                    for (wrist, x) in [(left, across), (right, -across)] {
                        assert!((wrist.z - (FACE_Z + onto)).abs() < 0.01, "onto the top: {what}");
                        assert!((wrist.y - (height + over)).abs() < 0.01, "over it: {what}");
                        assert!((wrist.x - x).abs() < 0.01, "along the face from the probe's point: {what}");
                    }
                    held += 1;
                }
                sim.step(&TickActions::NEUTRAL);
            }
            assert!(held >= 10, "{height} m at {degrees}°: held for {held} steps");
        }
    }
}

/// A ledge whose side ends near where the probe met its face, approached at 45° from that side: the face's ray,
/// cast along her heading, passes the corner and meets the side, which lies nearer the probe's goal than the face
/// does, so it isn't taken and her hands go square ahead of her heading instead of along the side, turned a
/// quarter (M6 A18).
#[test]
fn a_mantles_hands_never_take_a_side_met_past_its_corner() {
    let height = 1.5;
    for degrees in [45.0_f32, -45.0] {
        let heading = det::direction_from_yaw(degrees.to_radians());
        // The face from x 0.25 m past the probe's point on the side her ray comes from, 3 m on the other.
        let (min_x, max_x) = if heading.x > 0.0 { (-0.25, 3.0) } else { (-3.0, 0.25) };
        let ledge = block(1, Vec3::new(min_x, 0.0, FACE_Z), Vec3::new(max_x, height, FACE_Z + 2.0));
        let yaw = degrees.to_radians();
        let back = heading * (STANDS_OFF / det::cos(yaw));
        let (mut sim, actor) = heroine(vec![floor(), ledge], Vec3::new(0.0, 0.0, FACE_Z) - back, yaw);
        sim.step(&act(actor, Buttons::JUMP, Stick::CENTER));
        assert_eq!(sim.stats().mantles_started, 1, "at {degrees}°");
        let mut held = 0;
        for _ in 0..60 {
            let view = sim.actor(actor).unwrap();
            if let Some(aim) = body::hands_aim(&view) {
                let [left, right] = aim.points(|from, direction, reach| {
                    let hit = sim.physics().cast_ray(from, direction, reach, &traversal::ledge_filter())?;
                    (hit.distance > 0.0).then_some(GroundHit { point: hit.point, normal: hit.normal })
                });
                // Along the side, the two would be at one x.
                let apart = (left.x - right.x).abs();
                assert!(apart > 0.2, "at {degrees}°, tick {held}: not along the side, {left} and {right}");
                held += 1;
            }
            sim.step(&TickActions::NEUTRAL);
        }
        assert!(held >= 10, "at {degrees}°: held for {held} steps");
    }
}

/// A hit's reaction out of a mantle falls from its first tick: the mantle cut where it was last read did nothing
/// of that step, so it doesn't hold the height of what replaced it.
#[test]
fn a_reaction_out_of_a_mantle_falls_from_its_first_tick() {
    let (mut sim, actor) = before(2.0, 0.0);
    sim.step(&act(actor, Buttons::JUMP, Stick::CENTER));
    for _ in 0..12 {
        sim.step(&TickActions::NEUTRAL);
    }
    let mantling = sim.actor(actor).unwrap();
    assert!(mantling.moves.flight && mantling.position.y > 0.3, "on its way up: {}", mantling.position);

    assert!(sim.force_move(actor, Name::new("flinch")));
    sim.step(&TickActions::NEUTRAL);
    let hit = sim.actor(actor).unwrap();
    assert_eq!(hit.moves.current.map(|current| current.name), Some(Name::new("flinch")));
    assert!(!hit.moves.flight);
    assert!(hit.position.y < mantling.position.y, "{} from {}", hit.position, mantling.position);
}
