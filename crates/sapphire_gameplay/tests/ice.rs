//! Walkable ice (M6 V6b), on the heroine's moves and numbers and a zone of W2's water over a pit, its collider set
//! named by the zone, so the simulation stands the ice as it stands any zone's ([`zone_statics`]): a frozen lake's
//! and a frozen river's surface are ground she walks onto from the shore and stands on at the ice's height, and a
//! liquid lake and river beside them swim as before; walking off the ice's edge onto open water swims; a river's
//! ice reaches round a sharp bend and past its ends, and holds a steep bend's height; a diver swims under the ice and
//! back out; the water query still reports the water under the ice, frozen. Then the ice's colliders themselves:
//! numbered after the set and the terrain, nothing at all for a zone without ice, and a lake's triangles inside its
//! outline, either winding.

use sapphire_colliders::ColliderSet;
use sapphire_gameplay::zone::{has_ice, ice_colliders, outline_triangles, zone_statics};
use sapphire_gameplay::{
    ActorActions, ActorId, ActorSpawn, Buttons, GroundMode, SceneryFloor, SimConfig, Simulation, Stick,
    TickActions, TraversalMode, ZoneCast, ZoneEntry, ZoneGround, replay,
};
use sapphire_math::Vec3;
use sapphire_math::float_state::{DefaultFloats, FloatState};
use sapphire_physics::{ColliderId, Group, PhysicsWorld, StaticShape};
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;
use sapphire_zone::water::{WaterVolume, check_outline_points};
use sapphire_zone::{WaterSurface, WaterVolumes, Zone, ZoneDocument, ZoneGeometry};

use std::f32::consts::FRAC_PI_2;

mod support;

/// Every surface's height but the frozen river's, which falls along it, and the pit's bed under all of it.
const SURFACE: f32 = -0.25;
const BED: f32 = -3.0;
/// Where the heroine's feet hold under the surface, swimming: her `swim_depth` (0.75) of her height (1.6 m).
const LINE: f32 = SURFACE - 0.75 * 1.6;
/// The shore's edge: the deck stands west of it, its top at 0, and the pit east of it.
const SIDE: f32 = -6.0;
/// The zone's collider set, by the ID its document names.
const COLLIDERS: &str = "6b1ce0a1-7e5e-4d7a-9b6f-5d1c0a1ce6b0";

/// The deck and the pit's bed.
fn colliders() -> AlignedVec {
    let text = format!(
        r#"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (colliders: [
            (name: "bed", shape: Box(half_extents: (60.0, 0.5, 60.0)), position: (0.0, {:?}, 0.0)),
            (name: "deck", shape: Box(half_extents: (27.0, 2.0, 60.0)), position: ({:?}, -2.0, 0.0)),
        ]))"#,
        BED - 0.5,
        SIDE - 27.0,
    );
    let document = sapphire_colliders::ColliderDocument::from_ron(&text).expect("reads");
    document.cook().expect("cooks").to_cooked().expect("writes")
}

/// The zone, whose one spawner stands on the shore by the frozen lake, south to north: a frozen lake (`rink`) from the shore to x = 20 with open water (`open`) past it, a
/// liquid lake (`pool`), a frozen river (`glacier`) falling east from the shore, bending north-east at x = 14, a
/// liquid river (`stream`), and a level frozen river (`hairpin`) turning back 135° at x = 16. With `frozen` false,
/// every body is liquid, for a zone with no ice.
fn zone(frozen: bool) -> AlignedVec {
    let ice = if frozen { ", surface: Frozen" } else { "" };
    let text = format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), colliders: Some("{COLLIDERS}"), spawners: [
            (name: "shore", position: (-8.3, 0.0, -32.1), yaw_degrees: 90.0, spawns: "player"),
        ], water: [
            (name: "rink", shape: Lake(outline: [({SIDE:?}, -40.0), (20.0, -40.0), (20.0, -24.0), ({SIDE:?}, -24.0)], height: {SURFACE:?}){ice}),
            (name: "open", shape: Lake(outline: [(20.0, -40.0), (50.0, -40.0), (50.0, -24.0), (20.0, -24.0)], height: {SURFACE:?})),
            (name: "pool", shape: Lake(outline: [({SIDE:?}, -16.0), (50.0, -16.0), (50.0, -8.0), ({SIDE:?}, -8.0)], height: {SURFACE:?})),
            (name: "glacier", shape: River(points: [
                (at: ({SIDE:?}, {SURFACE:?}, 8.0), width: 6.0),
                (at: (14.0, -0.5, 8.0), width: 6.0),
                (at: (30.0, -0.75, 20.0), width: 8.0),
            ]){ice}),
            (name: "stream", shape: River(points: [(at: ({SIDE:?}, {SURFACE:?}, 32.0), width: 6.0), (at: (30.0, {SURFACE:?}, 32.0), width: 6.0)])),
            (name: "hairpin", shape: River(points: [
                (at: (0.0, {SURFACE:?}, 48.0), width: 6.0),
                (at: (16.0, {SURFACE:?}, 48.0), width: 6.0),
                (at: (8.928932, {SURFACE:?}, 55.07107), width: 6.0),
            ]){ice}),
        ]))"#
    );
    let document = ZoneDocument::from_ron(&text).expect("a good zone");
    let reflections = Some(AssetId::from_bytes([0x77; 16]));
    document
        .cook(ZoneGeometry { reflections, ..ZoneGeometry::default() })
        .expect("cooks")
        .to_cooked()
        .expect("archives")
}

/// A simulation on the zone, its statics the zone's own, with the heroine at `at` facing east.
fn heroine(at: Vec3) -> (Simulation, ActorId) {
    let mut sim = Simulation::new(SimConfig { max_actors: 4, ..SimConfig::default() });
    let (zone, colliders) = (zone(true), colliders());
    let id: AssetId = COLLIDERS.parse().expect("an ID");
    let read = |asked: AssetId| (asked == id).then_some(colliders.as_slice());
    sim.set_zone(Zone::read(&zone).expect("reads"), ZoneCast { moves: &[], controller: None }, read).unwrap();
    let set = replay::player_moves().unwrap();
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let actor =
        sim.spawn(ActorSpawn { position: at, yaw: FRAC_PI_2, moves, controller, ..ActorSpawn::default() });
    (sim, actor.unwrap())
}

fn feet(sim: &Simulation, actor: ActorId) -> Vec3 {
    sim.actor(actor).unwrap().position
}

fn mode(sim: &Simulation, actor: ActorId) -> (TraversalMode, GroundMode) {
    let state = sim.actor(actor).unwrap().controller.state;
    (state.traversal, state.mode)
}

/// Walks her east until her feet pass `x`, then lets her settle, at most `ticks` ticks of walking.
fn walk_east_past(sim: &mut Simulation, actor: ActorId, x: f32, ticks: u32) {
    let mut actions = TickActions::NEUTRAL;
    actions.set(actor, ActorActions { buttons: Buttons::NONE, stick: Stick::new(127, 0) }).unwrap();
    for _ in 0..ticks {
        if feet(sim, actor).x > x {
            break;
        }
        sim.step(&actions);
    }
    assert!(feet(sim, actor).x > x, "she walked past {x}: {}", feet(sim, actor));
    for _ in 0..60 {
        sim.step(&TickActions::NEUTRAL);
    }
}

/// The rest surface of the zone's body `name` over her feet.
fn surface_under(sim: &Simulation, name: &str, at: Vec3) -> f32 {
    let body = sim.zone().unwrap().water().iter().find(|body| body.name == name).expect("the body");
    body.column(at.x, at.z).expect("over it").surface_y
}

/// From the shore onto a frozen lake: she walks off the deck onto the ice and stands on it at its height, its
/// sample under her feet never taking her in.
#[test]
fn she_walks_from_the_shore_onto_a_frozen_lake_and_stands_on_the_ice() {
    let (mut sim, actor) = heroine(Vec3::new(SIDE - 2.0, 0.0, -32.0));
    walk_east_past(&mut sim, actor, 10.0, 240);
    assert_eq!(mode(&sim, actor), (TraversalMode::None, GroundMode::Grounded));
    let at = feet(&sim, actor);
    assert!((at.y - SURFACE).abs() < 1e-3, "on the ice, at its height: {at}");
    assert_eq!(sim.stats().swims_started, 0);
}

/// Off the ice's edge onto open water, she swims: past the rink's east edge the water is `open`'s, liquid.
#[test]
fn walking_off_the_ice_onto_open_water_swims() {
    let (mut sim, actor) = heroine(Vec3::new(12.0, SURFACE + 0.1, -32.0));
    walk_east_past(&mut sim, actor, 21.0, 240);
    assert_eq!(mode(&sim, actor).0, TraversalMode::Swimming, "{}", feet(&sim, actor));
    for _ in 0..120 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert!((feet(&sim, actor).y - LINE).abs() < 1e-4, "at her line: {}", feet(&sim, actor));
    assert_eq!(sim.stats().swims_started, 1);
}

/// A liquid lake beside the ice swims as before: off the deck she falls in and swims.
#[test]
fn a_liquid_lake_beside_it_swims_as_before() {
    let (mut sim, actor) = heroine(Vec3::new(SIDE - 2.0, 0.0, -12.0));
    walk_east_past(&mut sim, actor, SIDE + 1.0, 240);
    assert_eq!(mode(&sim, actor).0, TraversalMode::Swimming, "{}", feet(&sim, actor));
}

/// From the shore onto a frozen river: she walks out along its first stretch and stands on its ice at the river's
/// surface there, which falls along it; a liquid river beside it swims as before.
#[test]
fn she_walks_onto_a_frozen_river_and_a_liquid_one_swims() {
    let (mut sim, actor) = heroine(Vec3::new(SIDE - 2.0, 0.0, 8.0));
    walk_east_past(&mut sim, actor, 8.0, 240);
    assert_eq!(mode(&sim, actor), (TraversalMode::None, GroundMode::Grounded));
    let at = feet(&sim, actor);
    let surface = surface_under(&sim, "glacier", at);
    assert!(surface < SURFACE, "the river falls: {surface}");
    assert!((at.y - surface).abs() < 1e-3, "on the ice, at the river's height: {at} over {surface}");
    assert_eq!(sim.stats().swims_started, 0);

    let (mut sim, actor) = heroine(Vec3::new(SIDE - 2.0, 0.0, 32.0));
    walk_east_past(&mut sim, actor, SIDE + 1.0, 240);
    assert_eq!(mode(&sim, actor).0, TraversalMode::Swimming, "{}", feet(&sim, actor));
}

/// Where a river's water rounds, its ice does: she stands on the hairpin's ice outside its 135° bend, toward its
/// rim, and on the round ends beyond its first and last points, at the surface's height, never falling to the bed.
#[test]
fn she_stands_on_a_rivers_ice_round_a_sharp_bend_and_past_its_ends() {
    // The bend's outer wedge, halfway round from the first stretch's side to the way the bend turns away from; past
    // the first point, back along the river; past the last, on along it. Each 2.6 m out, of a 3 m half width.
    let spots = [(17.443, 45.837), (-2.6, 48.0), (7.090, 56.909)];
    for (x, z) in spots {
        let (mut sim, actor) = heroine(Vec3::new(x, SURFACE + 0.05, z));
        for _ in 0..60 {
            sim.step(&TickActions::NEUTRAL);
        }
        assert_eq!(mode(&sim, actor), (TraversalMode::None, GroundMode::Grounded), "at ({x}, {z})");
        let at = feet(&sim, actor);
        assert!((at.y - SURFACE).abs() < 1e-3, "on the ice at ({x}, {z}): {at}");
        assert_eq!(surface_under(&sim, "hairpin", at), SURFACE, "over the river's water");
    }
}

/// A zone of one frozen river through `points` (`(x, y, z, width)`), its ice built as the simulation builds it.
fn river_ice(points: &[(f32, f32, f32, f32)]) -> (AlignedVec, PhysicsWorld) {
    let points: Vec<String> = points
        .iter()
        .map(|(x, y, z, width)| format!("(at: ({x:?}, {y:?}, {z:?}), width: {width:?})"))
        .collect();
    let text = format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), water: [
            (name: "fall", shape: River(points: [{}]), surface: Frozen),
        ]))"#,
        points.join(", ")
    );
    let reflections = Some(AssetId::from_bytes([0x77; 16]));
    let geometry = ZoneGeometry { reflections, ..ZoneGeometry::default() };
    let cooked = ZoneDocument::from_ron(&text).expect("a good zone").cook(geometry).expect("cooks");
    let cooked = cooked.to_cooked().expect("archives");
    let zone = Zone::read(&cooked).expect("reads");
    let world = PhysicsWorld::new(ice_colliders(&zone.simulation.water, ColliderId(0)).collect(), 0);
    (cooked, world.expect("builds"))
}

/// Down through a 10 cm grid over a frozen river through `points` (`(x, y, z, width)`), the ice against the surface
/// the water query reports: no hole and no ice past the banks, but within the outermost 3% of the width either side
/// of the edge (where the round ends' and the bends' chords fall short of the round edge). The most the ice stands
/// off the water's height, and how many points of the column the grid walked.
fn survey(points: &[(f32, f32, f32, f32)]) -> (f32, usize) {
    let widened =
        |scale: f32| -> Vec<_> { points.iter().map(|&(x, y, z, w)| (x, y, z, w * scale)).collect() };
    let (cooked, world) = river_ice(points);
    let ((slim, _), (fat, _)) = (river_ice(&widened(0.97)), river_ice(&widened(1.03)));
    let [zone, slim, fat] = [&cooked, &slim, &fat].map(|bytes| Zone::read(bytes).expect("reads"));
    let [body, slim, fat] = [&zone, &slim, &fat].map(|zone| &zone.simulation.water[0]);
    let filter = sapphire_physics::QueryFilter::new(Group::World.mask());
    let reach = points.iter().map(|point| point.3).fold(0.0, f32::max);
    let low =
        |axis: fn(&(f32, f32, f32, f32)) -> f32| points.iter().map(axis).fold(f32::MAX, f32::min) - reach;
    let high =
        |axis: fn(&(f32, f32, f32, f32)) -> f32| points.iter().map(axis).fold(f32::MIN, f32::max) + reach;
    let ([x0, z0], [x1, z1]) = ([low(|p| p.0), low(|p| p.2)], [high(|p| p.0), high(|p| p.2)]);
    let (mut columns, mut worst) = (0, 0.0f32);
    for i in 0..=((x1 - x0) * 10.0) as i32 {
        for k in 0..=((z1 - z0) * 10.0) as i32 {
            // Off the round numbers the triangles' edges run through, which a ray along an edge may pass between.
            let (x, z) = (x0 + i as f32 * 0.1 + 0.0137, z0 + k as f32 * 0.1 + 0.0071);
            let hit = world.cast_ray(Vec3::new(x, 50.0, z), Vec3::NEG_Y, 100.0, &filter);
            match (body.column(x, z), hit) {
                (Some(column), Some(hit)) => {
                    columns += 1;
                    worst = worst.max((hit.point.y - column.surface_y).abs());
                }
                (Some(column), None) => {
                    let surface = column.surface_y;
                    assert!(slim.column(x, z).is_none(), "no ice over ({x}, {z}), the water at {surface}")
                }
                (None, Some(hit)) => assert!(fat.column(x, z).is_some(), "ice past the bank: {hit:?}"),
                (None, None) => {}
            }
        }
    }
    (worst, columns)
}

/// A steep bend's ice holds its water's height everywhere over it: a frozen fall dropping 3 m over each 4 m stretch,
/// 8 m wide, bending 45° (the first review's case, where a strip mitred at the bend stood a body about a metre off
/// the water) and 90°, the sharpest whose cuts its stretches have room for. On the 10 cm grid, the ice is at the
/// surface the water query reports there, to a millimetre.
#[test]
fn a_steep_bends_ice_holds_its_waters_height() {
    let diagonal = 4.0 * std::f32::consts::FRAC_1_SQRT_2;
    let bent = [(0.0, 0.0, 0.0, 8.0), (4.0, -3.0, 0.0, 8.0), (4.0 + diagonal, -6.0, diagonal, 8.0)];
    let square = [(0.0, 0.0, 0.0, 8.0), (4.0, -3.0, 0.0, 8.0), (4.0, -6.0, 4.0, 8.0)];
    for points in [bent, square] {
        let (worst, columns) = survey(&points);
        assert!(columns > 5000, "the grid covers the river: {columns}");
        assert!(worst < 1e-3, "the ice holds the water's height, off by {worst} at most: {points:?}");
    }
}

/// A bend on a river whose width changes along it: 8 m narrowing to 4 m over 20 m, then turning 120°. The inner
/// banks, each tapering with its stretch, cross where the cut ends, so the ice leaves no sliver of water along the
/// inner bank bare and reaches past neither bank, and holds its level surface.
#[test]
fn a_tapered_bends_ice_follows_its_banks() {
    let (dx, dz) = (-5.0, 10.0 * 0.866_025_4);
    let points = [(0.0, -0.25, 0.0, 8.0), (20.0, -0.25, 0.0, 4.0), (20.0 + dx, -0.25, dz, 4.0)];
    let (worst, columns) = survey(&points);
    assert!(columns > 5000, "the grid covers the river: {columns}");
    assert!(worst < 1e-3, "off by {worst}");
}

/// The bend bisector runs from (0, 0) to (-2, 2) even though the banks cross at (-2, 2.6).
/// Both sides, and the strip beyond the narrower bank, belong on their own stretch's slope.
#[test]
fn a_falling_tapered_bend_changes_height_on_the_centreline_bisector() {
    for sign in [-1.0, 1.0] {
        for (first, last) in [(10.0, 4.0), (4.0, 10.0)] {
            let points = [(-10.0, 2.0, 0.0, first), (0.0, 0.0, 0.0, 4.0), (0.0, -2.0, sign * 10.0, last)];
            let (worst, columns) = survey(&points);
            assert!(columns > 5000);
            assert!(worst < 1e-3, "{points:?}: off by {worst}");
            let (cooked, world) = river_ice(&points);
            let zone = Zone::read(&cooked).expect("reads");
            let filter = sapphire_physics::QueryFilter::new(Group::World.mask());
            for (x, z) in [(-1.8, 2.2), (-1.5, 1.8), (-1.8, 1.5), (-2.2, 2.4), (-2.4, 2.2)] {
                let z = sign * z;
                let column = zone.simulation.water[0].column(x, z).expect("over the river");
                let hit = world.cast_ray(Vec3::new(x, 50.0, z), Vec3::NEG_Y, 100.0, &filter).expect("ice");
                assert!((hit.point.y - column.surface_y).abs() < 1e-3, "{points:?} at ({x}, {z})");
            }
        }
    }
}

/// Past the cuts' room, a bend keeps square inner ends, overlapping: the frozen fall turning 120°, whose banks would
/// cross 6.9 m back along its 4 m stretches. The ice covers the water, as everywhere, and on this falling river
/// stands over its surface by at most what it falls from the point before the bend to the point after it (6 m), the
/// bound spec §5.12 states. It reaches it: the river folds back over itself, and the ice of its first point's round
/// end lies over the water past the bend. On the 90° bend above it is exact.
#[test]
fn a_bend_too_sharp_for_its_cuts_stands_within_the_rivers_fall() {
    let (dx, dz) = (-2.0, 4.0 * 0.866_025_4);
    let points = [(0.0, 0.0, 0.0, 8.0), (4.0, -3.0, 0.0, 8.0), (4.0 + dx, -6.0, dz, 8.0)];
    let (worst, columns) = survey(&points);
    assert!(columns > 3000, "the grid covers the river: {columns}");
    assert!(worst > 0.01, "the overlap stands off the water: {worst}");
    assert!(worst <= 6.0 + 1e-3, "within the river's fall across the bend: {worst}");
}

/// Under the ice is still water: from open water a dive swims on under the frozen rink, the ice's sheet over her
/// head; coming up there, the sheet holds her under it, swimming; swum back out past its edge, she comes up to her
/// line in the open water. She enters the water once.
#[test]
fn a_diver_swims_under_the_ice_and_back_out() {
    let act = |actor, buttons, stick| {
        let mut actions = TickActions::NEUTRAL;
        actions.set(actor, ActorActions { buttons, stick }).unwrap();
        actions
    };
    let (mut sim, actor) = heroine(Vec3::new(26.0, SURFACE + 0.5, -32.0));
    for _ in 0..120 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert_eq!(mode(&sim, actor).0, TraversalMode::Swimming);
    sim.step(&act(actor, Buttons::DODGE, Stick::CENTER));
    assert_eq!(mode(&sim, actor).0, TraversalMode::Diving);
    for _ in 0..60 {
        sim.step(&TickActions::NEUTRAL);
    }
    let head = |sim: &Simulation| feet(sim, actor).y + 1.6;
    assert!(head(&sim) < SURFACE, "her head under the surface: {}", feet(&sim, actor));
    // West, under the rink's edge at x = 20, to its middle and on.
    let west = act(actor, Buttons::NONE, Stick::new(-127, 0));
    for _ in 0..900 {
        if feet(&sim, actor).x < 10.0 {
            break;
        }
        sim.step(&west);
        let traversal = mode(&sim, actor).0;
        assert!(
            matches!(traversal, TraversalMode::Diving | TraversalMode::Swimming),
            "{}",
            feet(&sim, actor)
        );
    }
    assert!(feet(&sim, actor).x < 10.0, "under the ice: {}", feet(&sim, actor));
    assert!(head(&sim) <= SURFACE + 1e-3, "under the sheet: {}", feet(&sim, actor));
    // Up, or tired: she rises to the sheet and it holds her under it, swimming.
    if mode(&sim, actor).0 == TraversalMode::Diving {
        sim.step(&act(actor, Buttons::DODGE, Stick::CENTER));
    }
    for _ in 0..180 {
        sim.step(&TickActions::NEUTRAL);
        assert_eq!(mode(&sim, actor).0, TraversalMode::Swimming, "{}", feet(&sim, actor));
        assert!(head(&sim) <= SURFACE + 1e-3, "held under the sheet: {}", feet(&sim, actor));
    }
    // Back out east past the edge, she comes up to her line in the open water.
    let east = act(actor, Buttons::NONE, Stick::new(127, 0));
    for _ in 0..900 {
        if feet(&sim, actor).x > 23.0 {
            break;
        }
        sim.step(&east);
    }
    for _ in 0..120 {
        sim.step(&TickActions::NEUTRAL);
    }
    assert_eq!(mode(&sim, actor).0, TraversalMode::Swimming);
    assert!((feet(&sim, actor).y - LINE).abs() < 1e-4, "at her line: {}", feet(&sim, actor));
    assert_eq!(sim.stats().swims_started, 1);
}

/// The query stays as W2 made it: under the ice it reports the frozen water down to the bed, where no swim starts,
/// since the floor's ray passes the ice; over the ice, where she stands, it reports none.
#[test]
fn the_query_still_reports_the_water_under_the_ice() {
    let (sim, _) = heroine(Vec3::new(SIDE - 2.0, 0.0, -32.0));
    let physics = sim.physics();
    let floor = |x, from_y, z, reach| physics.floor_below(Vec3::new(x, from_y, z), reach);
    let water = WaterVolumes::over(sim.zone().unwrap().water(), floor);
    let under = water.at(0.0, SURFACE - 1.0, -32.0).expect("in the water");
    assert_eq!(
        (under.surface, under.surface_y, under.depth),
        (WaterSurface::Frozen, SURFACE, Some(SURFACE - BED))
    );
    assert!(water.at(0.0, SURFACE + 1e-3, -32.0).is_none(), "over the ice is out of the water");
    // The fixed step's floor (M6 W2b) answers the same: its ray up from the surface passes the ice, as the floor's
    // ray down does, so the ice is no ground over its own water.
    let rays = std::cell::Cell::new(0);
    let scenery = WaterVolumes::over(sim.zone().unwrap().water(), SceneryFloor::new(physics, &rays));
    let under = scenery.at(0.0, SURFACE - 1.0, -32.0).expect("in the water");
    assert_eq!(
        (under.surface, under.surface_y, under.depth),
        (WaterSurface::Frozen, SURFACE, Some(SURFACE - BED))
    );
    assert!(scenery.at(0.0, SURFACE + 1e-3, -32.0).is_none(), "over the ice is out of the water");
    // A ray as anything else casts it meets the ice, at its height.
    let filter = sapphire_physics::QueryFilter::new(Group::World.mask());
    let hit = physics.cast_ray(Vec3::new(0.0, 2.0, -32.0), Vec3::NEG_Y, 10.0, &filter).expect("the ice");
    assert!((hit.point.y - SURFACE).abs() < 1e-5, "{hit:?}");
}

/// The ice stands after the set's colliders and the terrain's cells, one collider a frozen body in the zone's water
/// order, each in World and tagged Ice, every triangle facing up; a zone with no frozen body stands exactly its set,
/// digest and all.
#[test]
fn the_ice_stands_after_the_set_and_the_terrain_and_a_zone_without_ice_stands_none() {
    let colliders = colliders();
    let set = ColliderSet::read(&colliders).expect("reads");
    let (frozen, liquid) = (zone(true), zone(false));
    let (frozen, liquid) = (Zone::read(&frozen).expect("reads"), Zone::read(&liquid).expect("reads"));
    assert!(has_ice(&frozen.simulation.water) && !has_ice(&liquid.simulation.water));

    let alone = PhysicsWorld::from_cooked(set, 0).expect("builds");
    let none = PhysicsWorld::new(zone_statics(Some(set), None, &liquid.simulation.water).expect("good"), 0);
    assert_eq!(none.expect("builds").statics_digest(), alone.statics_digest(), "no ice: the set's alone");

    let cooked = support::terrain::cooked();
    let field = support::terrain::archived(&cooked);
    let statics = zone_statics(Some(set), Some(field), &frozen.simulation.water).expect("good");
    let (set_count, cells) = (set.colliders.len(), field.cells.len());
    assert_eq!(
        statics.len(),
        set_count + cells + 3,
        "the set, the terrain, then a lake's ice and two rivers'"
    );
    let ids: Vec<u32> = statics.iter().map(|collider| collider.id.0).collect();
    assert_eq!(ids, (0..statics.len() as u32).collect::<Vec<_>>());
    let ice = &statics[set_count + cells..];
    let made: Vec<_> =
        ice_colliders(&frozen.simulation.water, ColliderId((set_count + cells) as u32)).collect();
    assert_eq!(ice, &made[..]);
    for collider in ice {
        assert_eq!(collider.memberships, Group::World | Group::Ice);
        let StaticShape::Mesh { vertices, indices } = &collider.shape else { panic!("a mesh") };
        for &[a, b, c] in indices {
            let [a, b, c] = [a, b, c].map(|corner| vertices[corner as usize]);
            assert!((b - a).cross(c - a).y > 0.0, "every triangle faces up");
        }
    }
    // The lake's sheet is its outline at its height, in two triangles. A river's: each stretch's polygon, square at
    // an end and cut on a bend's inner side (3 triangles a stretch), then 16 at the outer wedge and each end.
    // The falling glacier widens on its second stretch, adding a triangle between the bisector and the bank.
    let order: Vec<_> =
        frozen.simulation.water.iter().filter(|body| body.surface() == WaterSurface::Frozen).collect();
    for (collider, body) in ice.iter().zip(order) {
        let StaticShape::Mesh { vertices, indices } = &collider.shape else { panic!("a mesh") };
        match body.name.as_str() {
            "rink" => {
                assert_eq!(indices.len(), 2);
                assert!(vertices.iter().all(|vertex| vertex.y == SURFACE));
            }
            "glacier" => {
                let triangles = 3 + 4 + 3 * 16;
                assert_eq!((vertices.len(), indices.len()), (3 * triangles, triangles));
                // The bisector reaches the first bank at (13, 11), a metre along each
                // stretch from the bend. Their heights differ by 2.5 cm there.
                for y in [-0.4875, -0.5125] {
                    let split = Vec3::new(13.0, y, 11.0);
                    assert!(vertices.iter().any(|v| v.distance(split) < 1e-5), "{split:?}");
                }
            }
            "hairpin" => assert_eq!(indices.len(), 2 * 3 + 3 * 16),
            other => panic!("{other} isn't frozen"),
        }
    }
    assert!(PhysicsWorld::new(statics, 0).is_ok());
}

/// Twice the area of a polygon of `(x, z)` points, positive counter-clockwise seen from above.
fn twice_area(points: &[[f32; 2]]) -> f32 {
    let turn =
        |a: [f32; 2], b: [f32; 2], c: [f32; 2]| (b[1] - a[1]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[1] - a[1]);
    (1..points.len() - 1).map(|i| turn(points[0], points[i], points[i + 1])).sum()
}

/// Whether `(x, z)` lies inside the polygon, by the even-odd rule.
fn inside(points: &[[f32; 2]], x: f32, z: f32) -> bool {
    let mut odd = false;
    for (i, &[ax, az]) in points.iter().enumerate() {
        let [bx, bz] = points[(i + 1) % points.len()];
        if (az > z) != (bz > z) && x < ax + (z - az) / (bz - az) * (bx - ax) {
            odd = !odd;
        }
    }
    odd
}

/// A zone is loaded, shelved and entered in play, between steps, where nothing of a run's set-up holds its thread's
/// floating-point state: a thread a library left rounding another way stands the same ice, bends and all, and the
/// same heroine on the shore (M7 D1).
#[test]
fn a_zone_entered_in_play_on_a_spoiled_thread_is_the_same_zone() {
    let (zone, colliders) = (zone(true), colliders());
    let id: AssetId = COLLIDERS.parse().expect("an ID");
    let enter = |sim: &mut Simulation, actor| {
        let read = |asked: AssetId| (asked == id).then_some(colliders.as_slice());
        let ground =
            ZoneGround::from_cooked(AssetId::from_bytes([9; 16]), "zone", &zone, read).expect("loads");
        let zone = sim.add_zone(ground).expect("shelves");
        sim.enter_zone(ZoneEntry { zone, spawner: 0 }, actor).expect("enters");
    };
    let digests = |sim: &mut Simulation| {
        let entered = sim.physics().statics_digest();
        sim.step(&TickActions::NEUTRAL);
        (entered, sim.checksum())
    };
    let (mut sim, actor) = heroine(Vec3::new(SIDE - 2.0, 0.0, -32.0));
    enter(&mut sim, actor);
    let right = digests(&mut sim);
    for &(name, state) in FloatState::SPOILED {
        let (mut sim, actor) = heroine(Vec3::new(SIDE - 2.0, 0.0, -32.0));
        // SAFETY: the three calls that compute hold the default state.
        unsafe {
            state.spoil_while(|| {
                enter(&mut sim, actor);
                assert_eq!(DefaultFloats::hold().found(), Some(state), "{name}: it was spoiled throughout");
            });
        }
        assert_eq!(digests(&mut sim), right, "{name}");
    }
}

/// A lake's triangles: for concave outlines a lake may have (a comb with three teeth and a corner on a straight
/// edge, the same the other way round, and a spiral), each faces up, lies inside the outline (its middle and the
/// middles of its edges), and together they cover its area, the same triangles every time.
#[test]
fn a_lakes_outline_triangulates_inside_itself_either_way_round() {
    let comb: Vec<[f32; 2]> = vec![
        [0.0, 0.0],
        [5.0, 0.0],
        [10.0, 0.0],
        [10.0, 10.0],
        [8.0, 10.0],
        [8.0, 3.0],
        [6.0, 3.0],
        [6.0, 10.0],
        [4.0, 10.0],
        [4.0, 3.0],
        [2.0, 3.0],
        [2.0, 10.0],
        [0.0, 10.0],
    ];
    let reversed: Vec<[f32; 2]> = comb.iter().rev().copied().collect();
    let spiral: Vec<[f32; 2]> = vec![
        [0.0, 0.0],
        [9.0, 0.0],
        [9.0, 9.0],
        [2.0, 9.0],
        [2.0, 4.0],
        [6.0, 4.0],
        [6.0, 6.0],
        [4.0, 6.0],
        [4.0, 7.0],
        [7.0, 7.0],
        [7.0, 2.0],
        [0.0, 2.0],
    ];
    for outline in [&comb, &reversed, &spiral] {
        check_outline_points(outline).expect("a lake's outline");
        let triangles = outline_triangles(outline);
        assert!(triangles.len() <= outline.len() - 2);
        let mut covered = 0.0;
        for &[a, b, c] in &triangles {
            let [a, b, c] = [a, b, c].map(|corner| outline[corner as usize]);
            let area = twice_area(&[a, b, c]);
            assert!(area > 0.0, "faces up: {a:?} {b:?} {c:?}");
            covered += area;
            let mid = |p: [f32; 2], q: [f32; 2]| [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5];
            let middle = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0];
            for [x, z] in [middle, mid(a, b), mid(b, c), mid(c, a)] {
                // An edge's middle on the outline itself counts as in: nudge it toward the triangle's middle.
                let [x, z] = [x + (middle[0] - x) * 1e-3, z + (middle[1] - z) * 1e-3];
                assert!(inside(outline, x, z), "({x}, {z}) of {a:?} {b:?} {c:?} is outside");
            }
        }
        assert!(
            (covered - twice_area(outline).abs()).abs() < 1e-3,
            "{covered} covers {}",
            twice_area(outline)
        );
    }
    // The same triangles every time.
    assert_eq!(outline_triangles(&spiral), outline_triangles(&spiral));
}
