//! Terrain as ground (M6 W12b): the test terrain cooked in a zone on both cooks, loaded into a simulation, where a
//! character stands on its hills and falls through its hole as its field says; and walks through the character
//! controller over its height fields that the same walks over the same ground as triangle meshes stay beside, over
//! its hills, its valley, its cliff and its hole. W12a's `terrain_tests` cook the field itself.

use glam::{Vec2, Vec3};
use sapphire_gameplay::zone::{terrain_colliders, zone_statics};
use sapphire_gameplay::{
    ActorSpawn, ActorTransform, ControllerInput, ControllerProfile, ControllerState, GroundMode,
    ResolvedProfile, SimConfig, Simulation, TickActions, ZoneCast, step_controller,
};
use sapphire_physics::{BodyId, ColliderId, PhysicsStats, PhysicsWorld, StaticCollider, StaticShape};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_time::SimDuration;
use sapphire_zone::grid::Grid;
use sapphire_zone::terrain::{ArchivedCookedTerrainField, CellRange, SQUARE_TRIANGLES};

use super::clip_tests::{Tree, by_id};
use super::*;
use crate::terrain;
use crate::test_util::read_aligned;

const ZONE: AssetId = AssetId::from_bytes([0x72; 16]);

/// How far apart, in metres, a walk over the fields and the same one over the meshes may come: three of the four at
/// most the first, each at most the second. Jolt stores a mesh's corners in steps, a few micrometres off the field's,
/// and a shape may stop anywhere within 0.1 mm of touching, so each tick can add a little and nothing here puts the
/// two back together. The hills' walk, the furthest, comes 0.13 mm apart; a walk over the fields comes 0.09 mm from
/// itself if it's set down 0.01 mm to one side.
///
/// `sapphire_physics`' `tests/field.rs` is looser where it lets walks run on: of 96 walkers over ten seconds it holds
/// half to 0.1 mm, nine in ten to 2 mm and all to one move's length, 14 cm. One move from one place it holds to 0.1 mm.
const APART: [f32; 2] = [1e-4, 5e-4];

/// The test terrain's hole in cell (0, 0), as its squares `[first, past]` along X and along Z (`terrain.rs`).
const HOLE: [[f32; 2]; 2] = [[4.0, 7.0], [4.0, 6.0]];

/// The test terrain over two by two cells of 16 m in a zone of its own, cooked locked on `cook`: the zone's bytes.
fn cooked_zone(name: &str, cook: Cook) -> AlignedVec {
    let tree = Tree::new(name);
    let files = terrain::generate("hills", Grid { cell_size: 16.0 }, CellRange { min: [0, 0], max: [1, 1] })
        .expect("generates");
    terrain::write(&tree.content().join("ground"), &files).expect("writes");
    let document = files.iter().find(|file| file.path.ends_with(".terrain.ron")).expect("generated");
    let text = format!(
        r##"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0), terrain: Some("{}")))"##,
        document.sidecar.0
    );
    let path = tree.write("hills.zone.ron", text.as_bytes());
    tree.sidecar(&path, ZONE, ImportSettings::Zone(zone::ZoneSettings::default()));
    let cache = tree.dir.path().join("cache");
    let options = CookOptions { cook, cache: Some(&cache), locked: true, editor: false };
    let report = cook_dir_on(&tree.content(), &tree.out(), &options, 4).expect("cooks");
    read_aligned(&by_id(&report, ZONE).output)
}

fn field_of(zone: &AlignedVec) -> &ArchivedCookedTerrainField {
    Zone::read(zone).expect("reads").simulation.terrain.as_ref().expect("the zone has terrain")
}

/// The ground under `(x, z)` as the field says: the height on the triangle of its square that holds it, by the
/// terrain's own diagonal, or `None` over a hole or off the terrain.
fn surface(field: &ArchivedCookedTerrainField, x: f32, z: f32) -> Option<f32> {
    let side = field.side.to_native();
    let size = (side - 1) as f32;
    let (cx, cz) = ((x / size).floor(), (z / size).floor());
    let cell = field.cell(CellCoord { x: cx as i32, z: cz as i32 })?;
    let (u, v) = (x - cx * size, z - cz * size);
    let (i, j) = ((u.floor() as u32).min(side - 2), (v.floor() as u32).min(side - 2));
    if cell.is_hole(side, i, j) {
        return None;
    }
    let height =
        |di: u32, dj: u32| field.metres(cell.heights[((j + dj) * side + i + di) as usize].to_native());
    let (s, t) = (u - i as f32, v - j as f32);
    // Above the diagonal from (0, 0) to (1, 1) is the first triangle, (0, 0), (0, 1), (1, 1); below it the second.
    Some(if t >= s {
        height(0, 0) + s * (height(1, 1) - height(0, 1)) + t * (height(0, 1) - height(0, 0))
    } else {
        height(0, 0) + s * (height(1, 0) - height(0, 0)) + t * (height(1, 1) - height(1, 0))
    })
}

/// The field's colliders with each height field made the same ground as a triangle mesh, at the same pose, from
/// the cooked cell's own heights and `SQUARE_TRIANGLES`, skipping its holes.
fn as_meshes(field: &ArchivedCookedTerrainField) -> Vec<StaticCollider> {
    let side = field.side.to_native();
    terrain_colliders(field, ColliderId(0))
        .zip(field.cells.iter())
        .map(|(collider, cell)| {
            let vertices = (0..side)
                .flat_map(|j| (0..side).map(move |i| (i, j)))
                .map(|(i, j)| {
                    let value = cell.heights[(j * side + i) as usize].to_native();
                    Vec3::new(i as f32, field.metres(value), j as f32)
                })
                .collect();
            let mut indices = Vec::new();
            for j in 0..side - 1 {
                for i in 0..side - 1 {
                    if !cell.is_hole(side, i, j) {
                        indices.extend(
                            SQUARE_TRIANGLES
                                .map(|triangle| triangle.map(|[di, dj]| (j + dj) * side + i + di)),
                        );
                    }
                }
            }
            StaticCollider { shape: StaticShape::Mesh { vertices, indices }, ..collider }
        })
        .collect()
}

#[test]
fn the_test_terrain_cooks_loads_and_holds_a_character_where_its_field_says() {
    for (cook, label) in [(Cook::Desktop, "desktop"), (Cook::Mobile, "mobile")] {
        let zone = cooked_zone(&format!("terrain-ground-{label}"), cook);
        let field = field_of(&zone);
        let mut sim = Simulation::new(SimConfig::default());
        let controller = Some(sim.add_controller_profile(&ControllerProfile::default()).expect("a good one"));
        sim.set_zone(Zone::read(&zone).expect("reads"), ZoneCast { moves: &[], controller }, |_| None)
            .expect("the zone stands up with nothing but its own bytes");
        // On a hill's top, the valley's floor and the cliff's top; and over the hole's middle, at the height of the
        // ground beside it.
        let places = [(20.0, 8.0), (8.3, 20.0), (28.0, 28.0), (5.5, 5.0)];
        let actors: Vec<_> = places
            .iter()
            .map(|&(x, z)| {
                let start = surface(field, x, z).or(surface(field, x + 2.0, z)).expect("ground") + 0.05;
                let spawn =
                    ActorSpawn { position: Vec3::new(x, start, z), controller, ..ActorSpawn::default() };
                sim.spawn(spawn).expect("room")
            })
            .collect();
        for _ in 0..120 {
            sim.step(&TickActions::NEUTRAL);
        }
        for (&(x, z), actor) in places.iter().zip(actors) {
            let view = sim.actor(actor).expect("there");
            let feet = view.position;
            match surface(field, feet.x, feet.z) {
                Some(ground) if (x, z) != (5.5, 5.0) => {
                    assert_eq!(view.controller.state.mode, GroundMode::Grounded, "{label} at ({x}, {z})");
                    // The feet rest a skin over the triangles, a little more on a slope, where the capsule's
                    // round foot touches uphill of its axis.
                    assert!(
                        feet.y >= ground - 1e-3 && feet.y < ground + 0.1,
                        "{label}: {feet} over {ground}"
                    );
                }
                _ => {
                    let ground = surface(field, x + 2.0, z).expect("beside the hole");
                    assert!(
                        feet.y < ground - 5.0,
                        "{label}: through the hole to {feet}, not held at {ground}"
                    );
                    assert_ne!(view.controller.state.mode, GroundMode::Grounded, "{label}: still falling");
                }
            }
        }
    }
}

const BODY: BodyId = BodyId(1);

/// A body walking by the character controller, outside any simulation.
struct Walker {
    world: PhysicsWorld,
    transform: ActorTransform,
    state: ControllerState,
}

impl Walker {
    fn new(statics: Vec<StaticCollider>, profile: &ResolvedProfile, feet: Vec3) -> Self {
        let mut world = PhysicsWorld::new(statics, 4).expect("the ground builds");
        world.add_body(profile.body(BODY, feet, 0.0)).expect("it fits");
        Self {
            world,
            transform: ActorTransform { position: feet, yaw: 0.0 },
            state: ControllerState::default(),
        }
    }

    fn step(&mut self, profile: &ResolvedProfile, stick: Vec2, jump: bool) {
        let input = ControllerInput { stick, jump, ..ControllerInput::default() };
        let tick = SimDuration::from_ticks(1);
        step_controller(&mut self.world, BODY, &mut self.transform, &mut self.state, profile, &input, tick)
            .expect("the body is there");
    }
}

/// A walk's name, its start on the XZ plane, and its legs: the tick each ends and its stick.
type Walk = (&'static str, [f32; 2], Vec<(u32, Vec2)>);

/// Four walks, with jump pressed every 40 ticks on the cliff's.
fn walks() -> [Walk; 4] {
    [
        (
            "hills",
            [14.0, 22.0],
            vec![(60, Vec2::new(1.0, 0.6)), (140, Vec2::new(-0.4, 1.0)), (240, Vec2::new(-1.0, -0.8))],
        ),
        ("valley", [21.0, 10.0], vec![(150, Vec2::new(-1.0, 0.05)), (240, Vec2::new(0.3, 1.0))]),
        (
            "cliff",
            [17.0, 14.0],
            vec![(120, Vec2::new(1.0, 0.1)), (160, Vec2::new(0.0, 1.0)), (300, Vec2::new(-1.0, 0.0))],
        ),
        ("hole", [11.0, 5.0], vec![(240, Vec2::new(-0.6, 0.0))]),
    ]
}

#[test]
fn a_walk_over_the_test_terrains_fields_is_its_walk_over_the_same_meshes() {
    let zone = cooked_zone("terrain-walks", Cook::Desktop);
    let field = field_of(&zone);
    let profile = ResolvedProfile::new(&ControllerProfile::default()).expect("a good profile");
    let mut largest = Vec::new();
    let mut costs = [PhysicsStats::default(); 2];
    for (name, [x, z], legs) in walks() {
        let feet = Vec3::new(x, surface(field, x, z).expect("ground") + 0.02, z);
        let mut fields = Walker::new(zone_statics(None, Some(field), &[]).expect("good"), &profile, feet);
        let mut meshes = Walker::new(as_meshes(field), &profile, feet);
        let mut lowest = feet.y;
        let mut furthest_east = feet.x;
        let mut furthest_apart = 0.0f32;
        let end = legs.last().expect("a leg").0;
        for tick in 0..end {
            let stick = legs.iter().find(|(last, _)| tick < *last).expect("a leg").1;
            let jump = name == "cliff" && tick % 40 == 39;
            fields.step(&profile, stick, jump);
            meshes.step(&profile, stick, jump);
            let (a, b) = (fields.transform.position, meshes.transform.position);
            let apart = a.distance(b);
            furthest_apart = furthest_apart.max(apart);
            assert!(apart <= APART[1], "{name} at tick {tick}: the fields put it at {a}, the meshes at {b}");
            assert_eq!(fields.state.mode, meshes.state.mode, "{name} at tick {tick}");
            lowest = lowest.min(a.y);
            furthest_east = furthest_east.max(a.x);
        }
        for (cost, walker) in costs.iter_mut().zip([&mut fields, &mut meshes]) {
            let stats = walker.world.take_stats();
            cost.move_sweeps += stats.move_sweeps;
            cost.shape_casts += stats.shape_casts;
            cost.narrow_tests += stats.narrow_tests;
        }
        eprintln!("W12b: {name}: the walks over fields and meshes come {furthest_apart:e} m apart at most");
        largest.push(furthest_apart);
        let at = fields.transform.position;
        // Each walk went where it says it did.
        match name {
            "hills" => assert!(at.distance(feet) > 5.0, "the hills walk got somewhere: {at}"),
            // Down the valley's side and its floor, at least 6 m under where it set out.
            "valley" => {
                assert!(lowest < feet.y - 6.0, "it went down into the valley: {lowest} from {}", feet.y)
            }
            // The cliff stopped it short of x = 24, jumping at it; then it went back west over the hills.
            "cliff" => {
                assert!(furthest_east < 24.0, "the cliff held it: {furthest_east}");
                assert!(at.x < 20.0, "and it came away: {at}");
            }
            _ => {
                let in_hole =
                    (HOLE[0][0]..HOLE[0][1]).contains(&at.x) && (HOLE[1][0]..HOLE[1][1]).contains(&at.z);
                assert!(in_hole || at.y < 0.0, "it went into the hole: {at}");
                assert!(at.y < feet.y - 10.0, "and fell through it: {at}");
            }
        }
    }
    largest.sort_by(f32::total_cmp);
    assert!(largest[2] <= APART[0], "two of the four walks come further apart: {largest:?}");
    let per = |cost: &PhysicsStats| cost.narrow_tests as f32 / (cost.move_sweeps + cost.shape_casts) as f32;
    eprintln!(
        "W12b: narrow tests a sweep or cast: fields {:.1} ({} over {}), meshes {:.1} ({} over {})",
        per(&costs[0]),
        costs[0].narrow_tests,
        costs[0].move_sweeps + costs[0].shape_casts,
        per(&costs[1]),
        costs[1].narrow_tests,
        costs[1].move_sweeps + costs[1].shape_casts,
    );
}
