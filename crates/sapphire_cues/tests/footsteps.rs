//! A footstep hears the ground under the foot (M6 A6): a zone whose `surfaces` name a lawn grass and a path stone
//! plays the step cue's grass over the lawn and its stone over the path, through the shipped table's `events` rows
//! and the shipped step cue, on a mock mixer. Ground no row names, and no ground, play the cue's default, stone.
//! What fires a contact, and finds its ground, allocates nothing once warmed.

mod support;

use sapphire_assets::AssetId;
use sapphire_assets::graph::v2::Foot;
use sapphire_audio::{AudioFrame, AudioSystem, CueRng, Listener, MockBackend, MockCall};
use sapphire_core::Name;
use sapphire_core::alloc::{CountingAllocator, PER_THREAD_COUNTS, count_in_scope};
use sapphire_cues::{Contact, CueDispatcher, Underfoot};
use sapphire_ground::{Ground, RayTally};
use sapphire_math::{Quat, Vec3};
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_vfx::{EffectLibrary as VfxLibrary, VfxBudget, VfxWorld};
use sapphire_world::screen_effects::EffectLibrary as ScreenLibrary;
use sapphire_zone::{
    ArchivedCookedSurfaces, CookedColliderSurface, CookedSurfaceKind, CookedSurfaces, SurfaceMap,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);

/// The step cue's grass case, `footstep_grass_000` to `_004`, and its stone case, `footstep_concrete_000` to `_004`,
/// in the cue's order.
const GRASS: [&str; 5] = [
    "94219f34-c321-4f32-922a-b2cb1cbbfa90",
    "783ac3b4-b246-46a8-b237-3204a00f53b5",
    "b947197b-b335-4b41-bbd6-af312619f653",
    "ce490ab7-52a5-4636-8123-5e7255f4d702",
    "273203b4-dd7a-42d7-83cd-a42fb9a7f1c7",
];
const STONE: [&str; 5] = [
    "b6dd6b1f-1eb7-43e3-8ed9-49ded116db1c",
    "2335d401-1961-4411-8190-59a1d4e3ebe9",
    "9b379deb-aa7d-4b2f-8159-b39a982efe2b",
    "4b4b02d9-d31e-4477-aa2e-1cee335c363d",
    "1ef48620-eb67-42fa-88e8-ede168d1bf64",
];

/// A slab, its top at y = 0, centred on `x`.
fn slab(id: u32, x: f32) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(2.0, 0.5, 2.0) }),
        pose: Pose::new(Vec3::new(x, -0.5, 0.0), Quat::IDENTITY),
        memberships: Group::World.mask(),
    }
}

/// The zone's ground: a lawn (collider 0) west, a path (1) east and a step (2) north no row names, its colliders by
/// name in ID order as a cooked set has them, and its surfaces as the cook writes them, archived.
fn ground() -> (Ground, Vec<u8>) {
    let world = PhysicsWorld::new(vec![slab(0, -2.0), slab(1, 2.0), slab(2, 6.0)], 0).expect("a world");
    (
        Ground::on(&world),
        rkyv::to_bytes::<rkyv::rancor::Error>(&cooked_surfaces()).expect("archives").to_vec(),
    )
}

/// The surfaces [`ground`] archives: stone and grass, the lawn grass and the path stone.
fn cooked_surfaces() -> CookedSurfaces {
    CookedSurfaces {
        kinds: vec![
            CookedSurfaceKind { name: "stone".to_owned(), print: None },
            CookedSurfaceKind { name: "grass".to_owned(), print: None },
        ],
        colliders: vec![
            CookedColliderSurface { collider: "lawn".to_owned(), surface: 1 },
            CookedColliderSurface { collider: "path".to_owned(), surface: 0 },
        ],
        terrain: None,
        layers: Vec::new(),
    }
}

const COLLIDERS: [&str; 3] = ["lawn", "path", "step"];

struct Mixer {
    cues: CueDispatcher,
    vfx: VfxWorld,
    audio: AudioSystem<MockBackend>,
    random: CueRng,
}

impl Mixer {
    fn new() -> Self {
        let table = sapphire_cues::default_table();
        let (effects, presets) = (VfxLibrary::default_effects(), ScreenLibrary::default_effects());
        let tuning = sapphire_camera::CameraTuning::default_tuning();
        let cues = CueDispatcher::new(&table, &effects, &presets, &tuning).expect("resolves");
        let mut audio = AudioSystem::new(MockBackend::new());
        support::load_cue_documents(&mut audio);
        audio.backend_mut().reserve_calls(1 << 12);
        Self { cues, vfx: VfxWorld::new(effects, VfxBudget::DESKTOP_LOW, 7), audio, random: CueRng::new(7) }
    }

    /// The sounds the mixer started for one footstep of each foot at `x`: the frame's fire, then its update.
    fn heard_at(&mut self, x: f32, underfoot: Option<Underfoot<'_>>) -> Vec<AssetId> {
        let mut tally = RayTally::default();
        for (event, foot) in [("footstep_left", Foot::Left), ("footstep_right", Foot::Right)] {
            let from = Vec3::new(x, 0.08, 0.0);
            let footing = underfoot.and_then(|underfoot| underfoot.footing(from, &mut tally));
            let contact = Contact {
                event: Name::new(event),
                actor: None,
                foot: Some(foot),
                at: footing.map_or(from, |footing| footing.at),
                yaw: 0.0,
                normal: footing.map_or(Vec3::Y, |footing| footing.normal),
                ground: footing.and_then(|footing| footing.ground),
            };
            self.cues.fire_contact(contact, &mut self.vfx);
        }
        let seen = self.audio.backend().calls().len();
        self.audio.update(
            &AudioFrame { cues: self.cues.sounds(), ..AudioFrame::new(1.0 / 60.0, Listener::default()) },
            &mut self.random,
        );
        self.cues.end_frame(1.0 / 60.0, &mut ());
        let backend = self.audio.backend_mut();
        let started: Vec<_> = backend.calls()[seen..]
            .iter()
            .filter_map(|call| match call {
                MockCall::StartVoice { slot, sound, .. } => Some((*slot, *sound)),
                _ => None,
            })
            .collect();
        for &(slot, _) in &started {
            backend.finish(slot);
        }
        started.into_iter().map(|(_, sound)| sound).collect()
    }
}

fn ids(texts: &[&str]) -> Vec<AssetId> {
    texts.iter().map(|text| AssetId::from_text(text)).collect()
}

#[test]
fn grass_is_heard_over_a_grass_collider_and_stone_over_a_stone_one() {
    let (ground, bytes) = ground();
    let archived = rkyv::access::<ArchivedCookedSurfaces, rkyv::rancor::Error>(&bytes).expect("reads");
    let surfaces = SurfaceMap::new(archived, COLLIDERS);
    let underfoot = Underfoot { ground: &ground, surfaces: &surfaces, layers: None };
    let (grass, stone) = (ids(&GRASS), ids(&STONE));

    let mut tally = RayTally::default();
    let on_lawn = underfoot.footing(Vec3::new(-2.0, 0.08, 0.0), &mut tally).expect("the lawn");
    assert_eq!(on_lawn.ground.map(|ground| ground.name), Some(Name::new("grass")));
    assert!(on_lawn.at.y.abs() < 1e-4 && on_lawn.normal.abs_diff_eq(Vec3::Y, 1e-4), "{on_lawn:?}");
    assert_eq!(tally.rays, 1, "one ray a footstep, in the caller's tally");

    let mut mixer = Mixer::new();
    let lawn = mixer.heard_at(-2.0, Some(underfoot));
    assert_eq!(lawn.len(), 2, "a footstep each");
    assert!(lawn.iter().all(|sound| grass.contains(sound)), "grass over the lawn: {lawn:?}");
    let path = mixer.heard_at(2.0, Some(underfoot));
    assert_eq!(path.len(), 2);
    assert!(path.iter().all(|sound| stone.contains(sound)), "stone over the path: {path:?}");
    // Ground no row names, no ground under the foot and no zone at all play the cue's default.
    for (x, underfoot) in [(6.0, Some(underfoot)), (20.0, Some(underfoot)), (-2.0, None)] {
        let heard = mixer.heard_at(x, underfoot);
        assert_eq!(heard.len(), 2, "at {x}");
        assert!(heard.iter().all(|sound| stone.contains(sound)), "the default at {x}: {heard:?}");
    }
    let stats = mixer.cues.stats();
    assert_eq!((stats.clip_events, stats.clip_events_unmatched), (10, 0));
}

#[test]
fn an_event_no_row_names_fires_nothing_and_is_counted() {
    let mut mixer = Mixer::new();
    let contact = Contact {
        event: Name::new("no_such_event"),
        actor: None,
        foot: None,
        at: Vec3::ZERO,
        yaw: 0.0,
        normal: Vec3::Y,
        ground: None,
    };
    mixer.cues.fire_contact(contact, &mut mixer.vfx);
    assert!(mixer.cues.sounds().is_empty());
    assert_eq!(mixer.cues.contacts(), [contact], "kept for the frame all the same");
    assert_eq!(mixer.cues.stats().clip_events_unmatched, 1);
    mixer.cues.end_frame(1.0 / 60.0, &mut ());
    assert!(mixer.cues.contacts().is_empty(), "a frame's contacts are the frame's");
}

/// A foot on terrain takes the kind of the layer painted under it (M6 W13b): a terrain cell, meadow west and rock
/// east, under surfaces naming rock stone and the terrain grass, sounds grass on the meadow and stone on the rock;
/// with no layer's row, or no layers read, it's all the terrain's one kind, as A6 made it. Colliders keep their
/// rows either way.
#[test]
fn a_foot_on_terrain_takes_the_kind_of_the_layer_under_it() {
    use sapphire_zone::terrain::{Control, TerrainTile, TileFile};
    use sapphire_zone::{CellCoord, CookedLayerSurface, GroundLayers};

    // One 16 m cell at (1, 0), x from 16 to 32 m, standing past the set's three colliders as a terrain's cells do:
    // a slab its size under it is its collider here.
    let cell = StaticCollider {
        id: ColliderId(3),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(8.0, 0.5, 8.0) }),
        pose: Pose::new(Vec3::new(24.0, -0.5, 8.0), Quat::IDENTITY),
        memberships: Group::World.mask(),
    };
    let world = PhysicsWorld::new(vec![slab(0, -2.0), slab(1, 2.0), slab(2, 6.0), cell], 0).expect("a world");
    let ground = Ground::on(&world);
    let mut tile = TileFile::filled(17, Control::default(), [255; 4], 0, [0, 0]);
    for j in 0..17 {
        for i in 8..17 {
            tile.control[j * 17 + i] = Control { base: 1, ..Control::default() }.pack();
        }
    }
    let cooked =
        TerrainTile::of(CellCoord { x: 1, z: 0 }, tile, 1, [0.0, 1.0], None).to_cooked().expect("cooks");
    let layers = GroundLayers::of_tiles([TerrainTile::read(&cooked).expect("reads")]).expect("one tile");
    let surfaces = |rows: Vec<CookedLayerSurface>| {
        let cooked = CookedSurfaces { terrain: Some(1), layers: rows, ..cooked_surfaces() };
        rkyv::to_bytes::<rkyv::rancor::Error>(&cooked).expect("archives")
    };
    // The lawn and the path stand about z = 0; the cell from z = 0 to 16.
    let named = |bytes: &[u8], layers: Option<&GroundLayers>, x: f32| {
        let archived = rkyv::access::<ArchivedCookedSurfaces, rkyv::rancor::Error>(bytes).expect("reads");
        let map = SurfaceMap::new(archived, COLLIDERS);
        let underfoot = Underfoot { ground: &ground, surfaces: &map, layers };
        let z = if x < 16.0 { 0.0 } else { 4.0 };
        let footing = underfoot.footing(Vec3::new(x, 0.08, z), &mut RayTally::default());
        footing.expect("ground").ground.map(|ground| ground.name)
    };
    let (grass, stone) = (Some(Name::new("grass")), Some(Name::new("stone")));
    let rock = surfaces(vec![CookedLayerSurface { layer: 1, surface: 0 }]);
    assert_eq!(named(&rock[..], Some(&layers), 18.0), grass, "the meadow, no row's: the terrain's");
    assert_eq!(named(&rock[..], Some(&layers), 30.0), stone, "the rock");
    assert_eq!(named(&rock[..], Some(&layers), -2.0), grass, "the lawn's own row");
    assert_eq!(named(&rock[..], Some(&layers), 2.0), stone, "the path's own row");
    assert_eq!(named(&rock[..], None, 30.0), grass, "no layers read: the terrain's");
    let one = surfaces(Vec::new());
    assert_eq!(named(&one[..], Some(&layers), 30.0), grass, "no layer's row: A6's one kind");
}

#[test]
fn a_footstep_fires_and_finds_its_ground_with_no_allocation_once_warmed() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let (ground, bytes) = ground();
    let archived = rkyv::access::<ArchivedCookedSurfaces, rkyv::rancor::Error>(&bytes).expect("reads");
    let surfaces = SurfaceMap::new(archived, COLLIDERS);
    let underfoot = Underfoot { ground: &ground, surfaces: &surfaces, layers: None };
    let mut mixer = Mixer::new();
    let fire = |mixer: &mut Mixer| {
        let mut tally = RayTally::default();
        for x in [-2.0, 2.0, 6.0, 20.0] {
            let footing = underfoot.footing(Vec3::new(x, 0.08, 0.0), &mut tally);
            let contact = Contact {
                event: Name::new("footstep_left"),
                actor: None,
                foot: Some(Foot::Left),
                at: Vec3::new(x, 0.0, 0.0),
                yaw: 0.0,
                normal: Vec3::Y,
                ground: footing.and_then(|footing| footing.ground),
            };
            mixer.cues.fire_contact(contact, &mut mixer.vfx);
        }
        mixer.cues.end_frame(1.0 / 60.0, &mut ());
    };
    fire(&mut mixer);
    let ((), counts) = count_in_scope(|| fire(&mut mixer));
    assert_eq!(counts.allocations, 0, "four footsteps, their rays and the frame's end");
}

/// Every event a shipped graph sends has a row in the shipped table, so none plays nothing for a name's mistake.
#[test]
fn every_event_a_shipped_graph_sends_has_a_row() {
    let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
    let table = sapphire_cues::default_table();
    let (mut folders, mut sent) = (vec![content], 0);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("reads") {
            let path = entry.expect("reads").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.to_string_lossy().ends_with(".animgraph.ron") {
                let text = std::fs::read_to_string(&path).expect("reads");
                let graph = sapphire_assets::graph::v2::AnimGraph::from_document(&text).expect("a graph");
                for event in &graph.events {
                    let row = table.events().iter().any(|row| row.event == event.name);
                    assert!(row, "{}: `{}` has no row", path.display(), event.name);
                    sent += 1;
                }
            }
        }
    }
    assert!(sent >= 2, "the heroine's footsteps, at least");
}
