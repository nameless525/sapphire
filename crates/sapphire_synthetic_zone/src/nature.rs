//! The benchmark nature zone's simulation half (M6 W1): its water, its spawners, the clearing's encounter
//! volume, its checkpoint, the clearing's fight, the colliders that fight touches, a navmesh over the clearing
//! and, since M6 W13a, the terrain the whole zone stands on ([`land`]), built here in code as
//! [`super::district`]'s are.
//!
//! The zone itself is generated: `sapphire_pipeline`'s `bench::nature` writes its terrain's tiles and look,
//! trees, grass, day, weather plan, probes and walks from `bench/nature/` into a zone document that cooks like
//! any other. What a simulation reads of it stays compiled in (m5-plan §3, "The simulation's data"), so a fight
//! there builds it from here: the generator writes [`water`], [`spawners`], [`triggers`], [`checkpoints`],
//! [`encounter`], [`colliders`] and each cell's [`land::tile`] into its documents, and `sapphire_pipeline`'s
//! nature tests hold the generated document's simulation to [`simulation`], byte for byte, its terrain's field
//! among it, and its ground flat under [`CLEARING`]. [`built`] is what a scenario on the zone stands its
//! simulation on (`content/scenarios/nature-encounter.scenario.ron`).
//!
//! # Where things are
//!
//! The zone is [`HALF_EXTENT`] either way of the origin, in cells of [`CELL_SIZE`]: +X is east, +Z south. The
//! water is a lake in the meadow east of the middle, a river running into it from the north and a frozen pond
//! in the south-west, every surface at [`WATER_HEIGHT`] but the river's upper reach: since M6 H3b it runs
//! [`FALL_DROP`] higher, fast and shallow past rocks ([`ROCKS`]) and over a fall down to the rest, so its
//! cook reads rapids, a fall and the fall's foot; and since M6 H1b the sea at [`SEA_HEIGHT`], which the coast
//! falls into at the zone's east edge, the only ground lower ([`water`]). The clearing is a flat square of ground
//! [`FLAT_HALF`] either way of [`CLEARING`], south-west of the lake. The player starts at its south edge
//! facing north ([`START`]); six enemies wait in it in two rows of three, facing the way the player comes;
//! entering its volume ([`CLEARING_EVENT`]) starts the fight, all six in one wave: the party of three against
//! six (m6-plan, W1).
//!
//! # What a body meets
//!
//! The terrain everywhere ([`land::terrain_field`]), and over the clearing [`colliders`], the flat ground under
//! the fight, its top at 0, where the terrain is 0 too, and a box in each rock a body may meet ([`ROCKS`]); [`navmesh`] is the clearing's
//! square, a body's radius in from its edge. Trees and grass are presentation, and nothing collides with them.
//! Where the terrain is cut, at the cave mound's foot ([`land::PIT`], M6 W13c), a body falls through into a pit the
//! colliders floor and wall, which the navmesh, the clearing's alone, leaves out.

pub mod land;

use sapphire_colliders::{ColliderDocument, ColliderEntry, ColliderShape, Group, Rotation};
use sapphire_navmesh::{NO_NEIGHBOUR, NavMesh};
use sapphire_serialize::AssetId;
use sapphire_zone::grid::Grid;
use sapphire_zone::water::{RiverPoint, WaterBody, WaterShape, WaterSurface};
use sapphire_zone::{
    BuiltZone, Checkpoint, EncounterDocument, Spawner, Trigger, Volume, Wave, WaveStart, ZoneDocument,
    ZoneSimulation,
};

/// A cell's side, in metres: the zone's grid.
pub const CELL_SIZE: f32 = 64.0;
/// Half the zone's extent along X and Z, in metres: 2,048 by 1,280.
pub const HALF_EXTENT: [f32; 2] = [1024.0, 640.0];
/// The clearing's middle, `(x, z)`, where the fight is.
pub const CLEARING: [f32; 2] = [320.0, 320.0];
/// Half the side of the square about [`CLEARING`] whose ground is flat at 0 and collided, in metres.
pub const FLAT_HALF: f32 = 48.0;
/// The height every water surface lies at, in metres, but the sea's.
pub const WATER_HEIGHT: f32 = -0.5;
/// The sea's height, in metres (M6 H1b): under the valley's floor and every other low, so only the coast's east
/// falls into it.
pub const SEA_HEIGHT: f32 = -14.0;
/// The spawner the player starts at.
pub const START: &str = "player_start";
/// The event the clearing's volume raises, which starts its fight.
pub const CLEARING_EVENT: &str = "clearing_entered";
/// How many enemies the clearing's fight brings, at once.
pub const ENEMIES: usize = 6;
/// The name a scenario's `built` gives this zone, which is also the stem a stage finds its pack by (`--zone
/// nature`).
pub const ZONE_NAME: &str = "nature";
/// The lake's middle `(x, z)` and its radii along X and Z, in metres.
pub const LAKE: ([f32; 2], [f32; 2]) = ([480.0, 160.0], [72.0, 48.0]);
/// The frozen pond's middle `(x, z)` and its radii, in metres.
pub const POND: ([f32; 2], [f32; 2]) = ([-480.0, 512.0], [40.0, 32.0]);
/// How far south of the clearing's middle the player starts: outside the volume, on the flat ground.
const START_OUT: f32 = 30.0;
/// Half the clearing volume's side.
const VOLUME_HALF: f32 = 26.0;
/// The clearing fight's side.
const FACTION: u8 = 2;
/// How far the navmesh keeps from the clearing's edge, in metres: a body's radius.
const BODY_RADIUS: f32 = 0.5;
/// The half-side of the clearing's navmesh, in metres: the collided square's ([`FLAT_HALF`]) less a body's
/// radius, so a body that paths anywhere on it stands on the ground collider.
const NAV_HALF: f32 = FLAT_HALF - BODY_RADIUS;
/// The navmesh's cell, in metres: every corner lies on it.
const NAV_CELL: f32 = 0.5;
/// How far the river's upper reach runs over the rest of the water, in metres (M6 H3b): what its fall drops.
pub const FALL_DROP: f32 = 4.0;
/// The river's points, `(x, z, width, speed, rise)`, from the zone's north edge south into the lake, each
/// `rise` metres over [`WATER_HEIGHT`]. Its upper reach narrows and quickens past its first rock ([`ROCKS`]), then drops
/// [`FALL_DROP`] over 2.7 m across the ground (56°, past the 50° of a fall) and runs on as it did (M6 H3b); the
/// four points from the rock's down lie on one line. Since M6 W22 the land stands the upper reach on a shelf
/// ending in a cliff across the river ([`land::CLIFF`]), the pool at its foot.
const RIVER: [[f32; 5]; 10] = [
    [180.0, -640.0, 10.0, 1.4, FALL_DROP],
    [200.0, -480.0, 10.0, 1.4, FALL_DROP],
    [210.0, -460.0, 8.0, 3.0, FALL_DROP],
    [226.0, -428.0, 8.0, 3.0, FALL_DROP],
    [227.2, -425.6, 10.0, 2.0, 0.0],
    [260.0, -360.0, 12.0, 1.2, 0.0],
    [300.0, -220.0, 12.0, 1.2, 0.0],
    [380.0, -60.0, 14.0, 1.0, 0.0],
    [420.0, 60.0, 16.0, 0.8, 0.0],
    [440.0, 130.0, 16.0, 0.6, 0.0],
];
/// A rock the zone stands (M6 W22): one of the benchmark's cover species' variants (`bench/cover/`), which the
/// generator draws, and, if a body may meet it (in the water, or beside a walk or the falls), a box inside it the
/// simulation collides with. Its place is the simulation's, so the colliders and the drawing agree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rock {
    /// Its collider's name, when it has one, and its own.
    pub name: &'static str,
    /// The cover species and variant it's drawn as, scaled to `width` metres across.
    pub species: &'static str,
    pub variant: &'static str,
    pub width: f32,
    /// Its foot's middle `(x, z)`, and the height its foot stands at: the land's there, or, in the water, a share
    /// of its width under the surface ([`Rock::foot`]).
    pub at: [f32; 2],
    pub wet: Option<f32>,
    /// How far under the land a dry rock's foot stands, in metres, where the ground falls away under its downhill
    /// side (a terrace's riser, the cliff's step, a point's flank), so no gap opens under it.
    pub sink: f32,
    /// Its turn about +Y, in whole degrees.
    pub turn: f32,
    pub collides: bool,
}

/// What share of a river stone's width its collider's half-extent is, and how far over its foot the box's middle
/// stands: a box inside the drawn stone's planes, whichever way it's turned (the cover's `Rock` form cuts a sphere
/// no deeper than its `rough` share, so 0.15 of the width stays in).
pub const ROCK_BOX: [(&str, f32, f32); 1] = [("rock", 0.15, 0.225)];

/// An outcrop's box (M6 W22, line 47's review): fitted inside its variant's drawn stone (a search over the box's
/// height, shape and turn against every face of the cover's mesh, with 2% to spare), its half-extents `(x, y, z)`
/// and its middle's height over the foot as shares of the width, and its turn about +Y over the stone's, in
/// degrees.
pub type OutcropBox = ([f32; 3], f32, f32);

/// Each outcrop variant's colliders: a tall box, to a quarter of the width over the foot and more, and, where it
/// stands, a low wide one at the foot, reaching further out where the stone flares into the ground. Both stay
/// inside the stone; at a body's knee the cliff's two stones' faces stand at most 2.05 m (`cliff_west`) and 1.23 m
/// (`cliff_east`) beyond them, where the old cube (0.12 of the width) left 2.93 and 1.64 m. A mesh collider of
/// the stone's own faces would meet it exactly; the simulation can't build the cover's mesh, so that waits.
pub const OUTCROP_BOX: [(&str, &[OutcropBox]); 4] = [
    ("spur", &[([0.128, 0.163, 0.140], 0.167, 0.0), ([0.176, 0.065, 0.158], 0.067, 52.5)]),
    ("block", &[([0.211, 0.147, 0.190], 0.133, 0.0), ([0.217, 0.065, 0.228], 0.067, 75.0)]),
    ("crag", &[([0.130, 0.179, 0.137], 0.183, 0.0)]),
    ("tor", &[([0.130, 0.179, 0.143], 0.183, 0.0)]),
];

/// How far under the water's surface a wet rock's foot stands, as a share of its width: its collider's box stands
/// through the surface.
pub const WET_SINK: f32 = 0.2;

impl Rock {
    /// The height its foot stands at.
    #[must_use]
    pub fn foot(&self) -> f32 {
        self.wet.map_or_else(|| land::height(self.at) - self.sink, |surface| surface - WET_SINK * self.width)
    }

    /// Its colliders' names, middles, half-extents and turns about +Y in degrees: a river stone's one box by
    /// [`ROCK_BOX`], unturned and named as the rock; an outcrop's by its variant's [`OUTCROP_BOX`], turned with the
    /// stone, the first named as the rock and the second `<name>_foot`.
    #[must_use]
    pub fn colliders(&self) -> Vec<(String, [f32; 3], [f32; 3], f32)> {
        let foot = self.foot();
        if self.species == "outcrop" {
            let (_, boxes) = OUTCROP_BOX
                .iter()
                .find(|(variant, _)| *variant == self.variant)
                .expect("a variant OUTCROP_BOX names");
            return boxes
                .iter()
                .enumerate()
                .map(|(index, &(half, lift, turn))| {
                    let name = if index == 0 { self.name.to_owned() } else { format!("{}_foot", self.name) };
                    let middle = [self.at[0], foot + lift * self.width, self.at[1]];
                    (name, middle, half.map(|share| share * self.width), self.turn + turn)
                })
                .collect();
        }
        let (_, half, lift) = *ROCK_BOX
            .iter()
            .find(|(species, ..)| *species == self.species)
            .expect("a species ROCK_BOX names");
        vec![(
            self.name.to_owned(),
            [self.at[0], foot + lift * self.width, self.at[1]],
            [half * self.width; 3],
            0.0,
        )]
    }
}

/// The upper reach's surface, where the river's rocks above its fall stand.
const UPPER: f32 = WATER_HEIGHT + FALL_DROP;

/// The zone's rocks (M6 W22): four in the river (H3b's rapids' rock first, where its block stood, one more above
/// the fall and two in its pool), each standing through the surface, so the river's cook reads an obstacle and
/// rapids there; outcrops either side of the falls' lip, on the lips of the valley's terraces' risers, on the
/// coast's two points and alone as landmarks, each sunk where the ground falls away under it ([`Rock::sink`]).
/// Those by the water collide; the rest stand where no walk comes.
pub const ROCKS: [Rock; 18] = [
    Rock {
        name: "river_rock",
        species: "rock",
        variant: "large",
        width: 2.2,
        at: [218.9, -444.5],
        wet: Some(UPPER),
        sink: 0.0,
        turn: 30.0,
        collides: true,
    },
    Rock {
        name: "river_rock_above",
        species: "rock",
        variant: "medium",
        width: 1.4,
        at: [212.2, -451.1],
        wet: Some(UPPER),
        sink: 0.0,
        turn: 105.0,
        collides: true,
    },
    Rock {
        name: "river_rock_pool_east",
        species: "rock",
        variant: "large",
        width: 2.6,
        at: [231.4, -423.4],
        wet: Some(WATER_HEIGHT),
        sink: 0.0,
        turn: 60.0,
        collides: true,
    },
    Rock {
        name: "river_rock_pool_west",
        species: "rock",
        variant: "medium",
        width: 1.6,
        at: [224.2, -420.9],
        wet: Some(WATER_HEIGHT),
        sink: 0.0,
        turn: 165.0,
        collides: true,
    },
    Rock {
        name: "cliff_west",
        species: "outcrop",
        variant: "block",
        width: 8.0,
        at: [217.4, -424.2],
        wet: None,
        sink: 0.5,
        turn: 15.0,
        collides: true,
    },
    Rock {
        name: "cliff_east",
        species: "outcrop",
        variant: "spur",
        width: 6.0,
        at: [235.4, -433.0],
        wet: None,
        sink: 0.0,
        turn: 75.0,
        collides: true,
    },
    Rock {
        name: "valley_east",
        species: "outcrop",
        variant: "crag",
        width: 13.0,
        at: [721.0, -410.3],
        wet: None,
        sink: 0.7,
        turn: 45.0,
        collides: false,
    },
    Rock {
        name: "valley_west",
        species: "outcrop",
        variant: "block",
        width: 9.0,
        at: [477.0, -510.9],
        wet: None,
        sink: 1.15,
        turn: 120.0,
        collides: false,
    },
    Rock {
        name: "valley_north",
        species: "outcrop",
        variant: "crag",
        width: 12.0,
        at: [635.3, -560.5],
        wet: None,
        sink: 0.85,
        turn: 210.0,
        collides: false,
    },
    Rock {
        name: "valley_south",
        species: "outcrop",
        variant: "block",
        width: 8.0,
        at: [545.1, -317.0],
        wet: None,
        sink: 1.4,
        turn: 300.0,
        collides: false,
    },
    Rock {
        name: "valley_ledge",
        species: "outcrop",
        variant: "spur",
        width: 5.0,
        at: [739.0, -327.1],
        wet: None,
        sink: 1.8,
        turn: 90.0,
        collides: false,
    },
    Rock {
        name: "point_north",
        species: "outcrop",
        variant: "crag",
        width: 12.0,
        at: [962.0, -384.0],
        wet: None,
        sink: 0.0,
        turn: 30.0,
        collides: false,
    },
    Rock {
        name: "point_north_tip",
        species: "outcrop",
        variant: "block",
        width: 8.0,
        at: [990.0, -374.0],
        wet: None,
        sink: 1.7,
        turn: 150.0,
        collides: false,
    },
    Rock {
        name: "point_south",
        species: "outcrop",
        variant: "crag",
        width: 10.0,
        at: [964.0, 298.0],
        wet: None,
        sink: 0.0,
        turn: 255.0,
        collides: false,
    },
    Rock {
        name: "landmark_meadow",
        species: "outcrop",
        variant: "tor",
        width: 18.0,
        at: [120.0, -300.0],
        wet: None,
        sink: 0.0,
        turn: 60.0,
        collides: false,
    },
    Rock {
        name: "landmark_pond",
        species: "outcrop",
        variant: "tor",
        width: 16.0,
        at: [-200.0, 540.0],
        wet: None,
        sink: 0.0,
        turn: 195.0,
        collides: false,
    },
    Rock {
        name: "landmark_east",
        species: "outcrop",
        variant: "tor",
        width: 20.0,
        at: [760.0, 140.0],
        wet: None,
        sink: 0.0,
        turn: 330.0,
        collides: false,
    },
    Rock {
        name: "landmark_forest",
        species: "outcrop",
        variant: "crag",
        width: 14.0,
        at: [-700.0, -450.0],
        wet: None,
        sink: 0.0,
        turn: 15.0,
        collides: false,
    },
];

/// The clearing's encounter, by the ID the generator gives it: `nature/clearing.encounter.ron` under the benchmark.
#[must_use]
pub fn encounter_id() -> AssetId {
    crate::BENCH_ROOT.sub_asset("nature/clearing.encounter.ron")
}

/// The zone's collider set, by the ID the generator gives it: `nature/nature.colliders.ron`.
#[must_use]
pub fn colliders_id() -> AssetId {
    crate::BENCH_ROOT.sub_asset("nature/nature.colliders.ron")
}

/// An ellipse's outline about `middle` with `radii`, its sixteen points from +X.
fn ellipse((middle, radii): ([f32; 2], [f32; 2])) -> Vec<[f32; 2]> {
    crate::DIRECTIONS.iter().map(|[c, s]| [middle[0] + c * radii[0], middle[1] + s * radii[1]]).collect()
}

/// The zone's water: the lake, the river into it, the frozen pond, which nobody swims in, and the sea (M6 H1b),
/// last, so a lake answers before it where both are. Their surfaces are presentation: the generator names each
/// lake's and river's reflection probe and the sea's material, which no simulation reads.
#[must_use]
pub fn water() -> Vec<WaterBody> {
    let body = |name: &str, shape: WaterShape, surface: WaterSurface| WaterBody {
        name: name.to_owned(),
        shape,
        surface,
        material: None,
        swim: surface == WaterSurface::Liquid,
        probe: None,
        shore_margin: 1.0,
    };
    let river = RIVER
        .iter()
        .map(|&[x, z, width, speed, rise]| RiverPoint { at: [x, WATER_HEIGHT + rise, z], width, speed })
        .collect();
    vec![
        body("lake", WaterShape::Lake { outline: ellipse(LAKE), height: WATER_HEIGHT }, WaterSurface::Liquid),
        body("river", WaterShape::River { points: river }, WaterSurface::Liquid),
        body(
            "frozen_pond",
            WaterShape::Lake { outline: ellipse(POND), height: WATER_HEIGHT },
            WaterSurface::Frozen,
        ),
        body(SEA, WaterShape::Ocean { height: SEA_HEIGHT }, WaterSurface::Liquid),
    ]
}

/// The sea's body's name.
pub const SEA: &str = "sea";

/// The zone's spawners: the player's start at the clearing's south edge, facing north, and the clearing's six
/// enemies, spawning `kinds` in turn.
fn spawners_of(kinds: &[&str]) -> Vec<Spawner> {
    let spawner = |name: String, position: [f32; 3], yaw_degrees: f32, spawns: &str| Spawner {
        name,
        position,
        yaw_degrees,
        spawns: spawns.to_owned(),
        patrol: None,
    };
    let [x, z] = CLEARING;
    let mut spawners = vec![spawner(START.to_owned(), [x, 0.0, z + START_OUT], 180.0, "player")];
    // Two rows of three across the clearing's middle, facing south (+Z), the way the player comes.
    for (index, (dx, dz)) in
        [-10.0_f32, 0.0, 10.0].iter().flat_map(|&dx| [-12.0_f32, -2.0].map(|dz| (dx, dz))).enumerate()
    {
        spawners.push(spawner(enemy_spawner(index), [x + dx, 0.0, z + dz], 0.0, kinds[index % kinds.len()]));
    }
    spawners
}

/// The zone's spawners, the clearing's enemies a warrior and a Lancer in turn: what the generated document
/// holds (a scenario's `enemies` decides what a fight brings).
#[must_use]
pub fn spawners() -> Vec<Spawner> {
    spawners_of(&["warrior", "lancer"])
}

/// The name of the clearing's `index`th enemy spawner.
#[must_use]
pub fn enemy_spawner(index: usize) -> String {
    format!("clearing_spawn_{:02}", index + 1)
}

/// The clearing's encounter volume, up to a character's height and a quarter metre under the ground.
#[must_use]
pub fn triggers() -> Vec<Trigger> {
    vec![Trigger {
        name: "clearing".to_owned(),
        position: [CLEARING[0], 1.25, CLEARING[1]],
        volume: Volume::Box { half_extents: [VOLUME_HALF, 1.5, VOLUME_HALF] },
        event: CLEARING_EVENT.to_owned(),
    }]
}

/// Where a walk comes back to: the player's start, outside the clearing's volume.
#[must_use]
pub fn checkpoints() -> Vec<Checkpoint> {
    vec![Checkpoint {
        name: "clearing".to_owned(),
        position: [CLEARING[0], 0.0, CLEARING[1] + START_OUT],
        yaw_degrees: 180.0,
        volume: Volume::Box { half_extents: [4.0, 1.5, 1.0] },
    }]
}

/// The clearing's fight: its six enemies in one wave, a few ticks apart, with three tokens between them.
#[must_use]
pub fn encounter() -> EncounterDocument {
    EncounterDocument {
        starts_on: CLEARING_EVENT.to_owned(),
        faction: FACTION,
        tokens: 3,
        token_rest: 30,
        waves: vec![Wave {
            when: WaveStart::Start,
            gap: 6,
            spawners: (0..ENEMIES).map(enemy_spawner).collect(),
        }],
    }
}

/// How thick the pit's floor and walls are, in metres.
const PIT_WALL: f32 = 0.5;

/// The zone's colliders: the clearing's flat ground, its top at 0, the pit under the terrain's cut (M6 W13c,
/// [`land::PIT`]): its floor, a box whose top is the pit's floor, and a wall outside each edge of the cut, from
/// under the floor up to just under the lowest ground over it, so no wall stands out of the terrain beside the
/// cut; then a box inside each of [`ROCKS`] a body may meet (M6 W22), the river's among them, which its cook reads
/// as obstacles (H3b's rapids).
#[must_use]
pub fn colliders() -> ColliderDocument {
    let box_of = |name: &str, min: [f32; 3], max: [f32; 3]| ColliderEntry {
        name: name.to_owned(),
        shape: ColliderShape::Box { half_extents: [0, 1, 2].map(|axis| (max[axis] - min[axis]) * 0.5) },
        position: [0, 1, 2].map(|axis| (min[axis] + max[axis]) * 0.5),
        rotation: Rotation::None,
        groups: vec![Group::World],
    };
    let pit = land::PIT;
    let ([x0, z0], [x1, z1], floor) = (pit.min, pit.max, pit.floor());
    let (bottom, w) = (floor - 1.0, PIT_WALL);
    // A wall from `[x, z]` to `[x, z]`, from under the floor to a little under the lowest sample of every square
    // over it: never out of the ground, whichever way a square's triangles fall.
    let wall = |name: &str, [x0, z0]: [f32; 2], [x1, z1]: [f32; 2]| {
        let mut top = f32::MAX;
        for z in z0.floor() as i32..=z1.ceil() as i32 {
            for x in x0.floor() as i32..=x1.ceil() as i32 {
                top = top.min(land::Pit::ground([x as f32, z as f32]));
            }
        }
        box_of(name, [x0, bottom, z0], [x1, top - 0.05, z1])
    };
    let colliders = vec![
        box_of(
            "clearing_ground",
            [CLEARING[0] - FLAT_HALF, -1.0, CLEARING[1] - FLAT_HALF],
            [CLEARING[0] + FLAT_HALF, 0.0, CLEARING[1] + FLAT_HALF],
        ),
        box_of("pit_floor", [x0 - w, floor - w * 2.0, z0 - w], [x1 + w, floor, z1 + w]),
        wall("pit_wall_west", [x0 - w, z0 - w], [x0, z1 + w]),
        wall("pit_wall_east", [x1, z0 - w], [x1 + w, z1 + w]),
        wall("pit_wall_north", [x0, z0 - w], [x1, z0]),
        wall("pit_wall_south", [x0, z1], [x1, z1 + w]),
    ];
    let rocks = ROCKS.iter().filter(|rock| rock.collides).flat_map(Rock::colliders).map(
        |(name, position, half_extents, turn)| ColliderEntry {
            name,
            shape: ColliderShape::Box { half_extents },
            position,
            rotation: if turn == 0.0 {
                Rotation::None
            } else {
                Rotation::AxisAngle { axis: [0.0, 1.0, 0.0], degrees: turn }
            },
            groups: vec![Group::World],
        },
    );
    let colliders = colliders.into_iter().chain(rocks).collect();
    ColliderDocument { colliders }
}

/// The zone's navmesh: the clearing's square, a body's radius in from its edge, as one polygon.
#[must_use]
pub fn navmesh() -> NavMesh {
    let cell = |v: f32| (v / NAV_CELL) as i32;
    let ([x0, z0], [x1, z1]) =
        ([CLEARING[0] - NAV_HALF, CLEARING[1] - NAV_HALF], [CLEARING[0] + NAV_HALF, CLEARING[1] + NAV_HALF]);
    NavMesh {
        origin: [0.0; 3],
        cell_size: NAV_CELL,
        cell_height: NAV_CELL,
        vertices: vec![
            [cell(x0), 0, cell(z0)],
            [cell(x0), 0, cell(z1)],
            [cell(x1), 0, cell(z1)],
            [cell(x1), 0, cell(z0)],
        ],
        polygon_starts: vec![0, 4],
        // West, south (+Z), east, north, as the district's are wound.
        corners: vec![0, 1, 2, 3],
        neighbours: vec![NO_NEIGHBOUR; 4],
        ground: Vec::new(),
    }
}

/// The zone's simulation half, as a cook of its generated document makes it: the document's, with the terrain's
/// field the cook builds from the generated tiles.
#[must_use]
pub fn simulation() -> ZoneSimulation {
    let mut simulation = document(&["warrior", "lancer"])
        .simulation()
        .expect("the nature zone's simulation half is a valid zone's");
    simulation.terrain = Some(land::terrain_field());
    simulation
}

/// The zone's simulation half as a document, the clearing's enemies spawning `kinds` in turn. It names no
/// terrain (a document that does is the cook's to read); [`built`] hands the field over beside it.
fn document(kinds: &[&str]) -> ZoneDocument {
    ZoneDocument {
        grid: Grid { cell_size: CELL_SIZE },
        placements: Vec::new(),
        instances: Vec::new(),
        lights: Vec::new(),
        probes: None,
        reflections: Vec::new(),
        day: None,
        rigs: None,
        sky: None,
        wind: None,
        weather: None,
        fog: None,
        froxels: None,
        colliders: Some(colliders_id()),
        spawners: spawners_of(kinds),
        triggers: triggers(),
        checkpoints: checkpoints(),
        splines: Vec::new(),
        navigation: None,
        encounters: vec![encounter_id()],
        exits: Vec::new(),
        ambient: None,
        water: water(),
        rooms: Vec::new(),
        weather_plan: None,
        foliage: None,
        volumes: Vec::new(),
        terrain: None,
        wind_volumes: Vec::new(),
        fog_volumes: Vec::new(),
        surfaces: None,
        anchors: Vec::new(),
        props: Vec::new(),
        sounds: None,
        effects: Vec::new(),
        ambience: None,
        shelter: false,
        layers: Vec::new(),
    }
}

/// The nature zone a scenario fights on, a [`sapphire_zone::BuildZone`]: its simulation half, the clearing's
/// six spawning `enemies` in turn.
///
/// # Errors
///
/// If `enemies` names no kind, or the colliders or the navmesh don't cook.
pub fn built(enemies: &[&str]) -> Result<BuiltZone, String> {
    if enemies.is_empty() {
        return Err(
            "the nature zone's clearing brings enemies of the kinds its scenario names, and it names none"
                .into(),
        );
    }
    let colliders = colliders().cook().and_then(|set| set.to_cooked()).map_err(|error| error.to_string())?;
    let navmesh = navmesh().to_cooked().map_err(|error| error.to_string())?;
    Ok(BuiltZone {
        document: document(enemies),
        encounters: vec![(encounter_id(), encounter())],
        colliders,
        navmesh: Some(navmesh),
        terrain: Some(land::terrain_field()),
    })
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec3;
    use sapphire_nav::{NavGraph, Reach};
    use sapphire_zone::CookedVolume;

    use super::*;

    #[test]
    fn the_clearing_holds_its_fight_and_the_start_lies_outside_it() {
        let simulation = simulation();
        let [trigger] = simulation.triggers.as_slice() else { panic!("one volume") };
        let CookedVolume::Box { half_extents } = trigger.volume else { panic!("a box") };
        let inside =
            |at: [f32; 3]| (0..3).all(|axis| (at[axis] - trigger.position[axis]).abs() <= half_extents[axis]);
        for index in 0..ENEMIES {
            let name = enemy_spawner(index);
            let spawner = simulation.spawners.iter().find(|spawner| spawner.name == name).unwrap();
            assert!(inside(spawner.position), "{name} stands in the clearing");
        }
        let start = simulation.spawners.iter().find(|spawner| spawner.name == START).unwrap().position;
        assert!(!inside(start), "the player starts outside the volume");
        assert!(
            half_extents[0] < FLAT_HALF && half_extents[2] < FLAT_HALF,
            "the volume is on the flat ground"
        );
    }

    #[test]
    fn the_fight_names_this_zones_spawners_and_its_volume() {
        let fight = encounter();
        fight.check().unwrap();
        let names: Vec<String> = spawners().into_iter().map(|spawner| spawner.name).collect();
        assert_eq!(fight.waves.iter().map(|wave| wave.spawners.len()).sum::<usize>(), ENEMIES);
        for name in fight.waves.iter().flat_map(|wave| &wave.spawners) {
            assert!(names.contains(name), "{name}");
        }
        assert_eq!(triggers()[0].event, fight.starts_on);
    }

    /// The water is three bodies the zone check accepts and the sea, every one clear of the clearing's flat ground,
    /// inside the zone, and the river ends in the lake.
    #[test]
    fn the_water_is_three_bodies_clear_of_the_clearing_and_the_sea() {
        let bodies = water();
        assert_eq!(bodies.len(), 4);
        assert_eq!(bodies[3].shape, WaterShape::Ocean { height: SEA_HEIGHT });
        let simulation = simulation();
        assert_eq!(simulation.water.len(), 4);
        let clear = |[x, z]: [f32; 2], reach: f32| {
            (x - CLEARING[0]).abs() > FLAT_HALF + reach || (z - CLEARING[1]).abs() > FLAT_HALF + reach
        };
        for (middle, radii) in [LAKE, POND] {
            for point in ellipse((middle, radii)) {
                assert!(clear(point, 0.0), "{point:?}");
                assert!(point[0].abs() < HALF_EXTENT[0] && point[1].abs() < HALF_EXTENT[1]);
            }
        }
        for [x, z, width, ..] in RIVER {
            assert!(clear([x, z], width * 0.5), "the river at ({x}, {z})");
            assert!(x.abs() <= HALF_EXTENT[0] && z.abs() <= HALF_EXTENT[1]);
        }
        let [x, z, ..] = RIVER[RIVER.len() - 1];
        let (middle, radii) = LAKE;
        let (dx, dz) = ((x - middle[0]) / radii[0], (z - middle[1]) / radii[1]);
        assert!(dx * dx + dz * dz < 1.0, "the river ends inside the lake");
    }

    /// The colliders and the navmesh come out the same bytes every time, the navmesh is one the simulation
    /// accepts, and everyone the fight brings, and whoever starts or comes back, stands on it.
    #[test]
    fn everyone_stands_on_the_navmesh_over_the_ground() {
        let cooked = || colliders().cook().unwrap().to_cooked().unwrap().into_vec();
        assert_eq!(cooked(), cooked());
        let mesh = navmesh().to_cooked().unwrap();
        assert_eq!(mesh.as_slice(), navmesh().to_cooked().unwrap().as_slice());
        let read = NavMesh::read(&mesh).expect("a navmesh the simulation accepts");
        assert_eq!(read.polygon_count(), 1);
        let graph = NavGraph::new(read);
        let reach = Reach { across: 0.0, vertical: 0.1 };
        let simulation = simulation();
        let places = simulation.spawners.iter().map(|spawner| (spawner.name.as_str(), spawner.position));
        let places =
            places.chain(simulation.checkpoints.iter().map(|point| (point.name.as_str(), point.position)));
        for (name, at) in places {
            assert!(
                graph.locate(Vec3::from_array(at), reach).is_some(),
                "{name} at {at:?} is off the navmesh"
            );
            let (dx, dz) = (at[0] - CLEARING[0], at[2] - CLEARING[1]);
            assert!(dx.abs() < FLAT_HALF && dz.abs() < FLAT_HALF, "{name} stands on the collided ground");
        }
        // The navmesh reaches the collided square's edge less a body's radius, and no further.
        let edge = FLAT_HALF - BODY_RADIUS;
        for [sx, sz] in [[1.0, 1.0], [-1.0, 1.0], [1.0, -1.0], [-1.0, -1.0]] {
            let inside = Vec3::new(CLEARING[0] + sx * (edge - 0.05), 0.0, CLEARING[1] + sz * (edge - 0.05));
            assert!(graph.locate(inside, reach).is_some(), "{inside:?} is off the navmesh");
            let outside = Vec3::new(CLEARING[0] + sx * (edge + 0.05), 0.0, CLEARING[1] + sz * (edge + 0.05));
            assert!(graph.locate(outside, reach).is_none(), "{outside:?} is on the navmesh");
        }
        let built = built(&["warrior"]).unwrap();
        assert_eq!(built.colliders.as_slice(), cooked().as_slice());
        assert_eq!(built.navmesh.as_deref(), Some(mesh.as_slice()));
    }

    /// The pit under the terrain's cut (M6 W13c): its floor's top is the pit's floor, each wall stands outside an
    /// edge of the cut and under the ground over it, a step out included, and the navmesh, the clearing's, leaves
    /// the pit out. That a body falls in and stays is `sapphire_gameplay`'s controller test.
    #[test]
    fn the_pit_is_floored_walled_under_the_ground_and_off_the_navmesh() {
        let pit = land::PIT;
        let document = colliders();
        let found = |name: &str| {
            let entry = document.colliders.iter().find(|entry| entry.name == name).expect(name);
            let ColliderShape::Box { half_extents } = entry.shape else { panic!("{name} is a box") };
            let min = [0, 1, 2].map(|axis| entry.position[axis] - half_extents[axis]);
            let max = [0, 1, 2].map(|axis| entry.position[axis] + half_extents[axis]);
            (min, max)
        };
        let (_, top) = found("pit_floor");
        assert_eq!(top[1], pit.floor());
        let ([x0, z0], [x1, z1]) = (pit.min, pit.max);
        for name in ["pit_wall_west", "pit_wall_east", "pit_wall_north", "pit_wall_south"] {
            let (min, max) = found(name);
            let outside = match name {
                "pit_wall_west" => max[0] <= x0,
                "pit_wall_east" => min[0] >= x1,
                "pit_wall_north" => max[2] <= z0,
                _ => min[2] >= z1,
            };
            assert!(outside, "{name} stands outside the cut");
            assert!(
                min[1] < pit.floor() && max[1] > pit.floor() + 2.0,
                "{name} walls the pit: {min:?}..{max:?}"
            );
            // Under the ground everywhere over it: the least of each square's corners, every half metre.
            for i in 0..=((max[0] - min[0]) * 2.0) as u32 {
                for j in 0..=((max[2] - min[2]) * 2.0) as u32 {
                    let (x, z) = (min[0] + i as f32 * 0.5, min[2] + j as f32 * 0.5);
                    let corners = [
                        [x.floor(), z.floor()],
                        [x.ceil(), z.floor()],
                        [x.floor(), z.ceil()],
                        [x.ceil(), z.ceil()],
                    ];
                    let ground = corners.map(land::Pit::ground).into_iter().fold(f32::MAX, f32::min);
                    assert!(max[1] < ground, "{name} stands out of the ground at ({x}, {z})");
                }
            }
        }
        let graph = NavGraph::new(NavMesh::read(&navmesh().to_cooked().unwrap()).unwrap());
        let [x, z] = pit.middle();
        let reach = Reach { across: 0.0, vertical: 4.0 };
        assert!(graph.locate(Vec3::new(x, pit.floor(), z), reach).is_none(), "the pit is off the navmesh");
    }

    /// A scenario's kinds spawn in turn at the clearing's six, and it has to name one.
    #[test]
    fn the_built_zone_spawns_the_kinds_it_is_given() {
        let built = built(&["warrior", "lancer", "striker"]).unwrap();
        let kinds: Vec<&str> = (0..ENEMIES)
            .map(|index| {
                let name = enemy_spawner(index);
                built.document.spawners.iter().find(|spawner| spawner.name == name).unwrap().spawns.as_str()
            })
            .collect();
        assert_eq!(kinds, ["warrior", "lancer", "striker", "warrior", "lancer", "striker"]);
        assert_eq!(built.document.colliders, Some(colliders_id()));
        assert_eq!(built.encounters, [(encounter_id(), encounter())]);
        assert!(super::built(&[]).is_err());
    }

    /// Each dry rock stands into its ground all round (M6 W22, line 47's review): the stone's buried share of its
    /// width (the outcrop's cover sinks a quarter of its 0.7 height) reaches below the lowest land under it, half
    /// its width out and nearer, so no gap opens under its downhill side.
    #[test]
    fn every_dry_rock_stands_into_its_ground() {
        for rock in ROCKS.iter().filter(|rock| rock.wet.is_none()) {
            let reach = 0.5 * rock.width;
            let mut lowest = f32::MAX;
            for k in 0..64 {
                let (sin, cos) = sapphire_math::det::sin_cos(k as f32 / 64.0 * std::f32::consts::TAU);
                for share in [0.5, 0.75, 1.0] {
                    let at = [rock.at[0] + share * reach * cos, rock.at[1] + share * reach * sin];
                    lowest = lowest.min(land::height(at));
                }
            }
            let gap = (rock.foot() - 0.175 * rock.width) - lowest;
            assert!(gap < 0.0, "{} stands {gap} m over its lowest ground", rock.name);
        }
    }
}
