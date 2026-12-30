//! The streamer on a synthetic zone, with a host that only keeps count: no GPU, and an uploader that
//! accepts everything.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use sapphire_assets::{AssetBudgets, MemoryPackSource, MountState};
use sapphire_math::Vec3;
use sapphire_synthetic_zone::SyntheticZone;
use sapphire_zone::{CookedProp, CookedPropLook, PropShape};

use super::*;

const SMALL: SyntheticZone = SyntheticZone::SMALL;
const PACK: &str = "zone_synthetic";
/// Far enough from the small zone that nothing's within any radius.
const FAR: [f32; 3] = [100_000.0, 0.0, 100_000.0];

/// A host that remembers what's placed.
#[derive(Default)]
struct Ledger {
    next: u32,
    meshes: Vec<(u32, AssetId, Mat4)>,
    /// Each mesh placed, with the cell it was placed as part of.
    cells: Vec<(AssetId, Option<InCell>)>,
    lights: Vec<u32>,
    effects: Vec<u32>,
    /// Each scatter set placed (M6 G2b): its cell and how many plants it held.
    scatter: Vec<(u32, [i32; 2], usize)>,
    first_tree: Option<[f32; 3]>,
    removed: u64,
}

impl CellHost for Ledger {
    type Placed = u32;

    fn place_mesh(&mut self, mesh: AssetId, transform: Mat4, cell: Option<InCell>) -> u32 {
        self.next += 1;
        self.meshes.push((self.next, mesh, transform));
        self.cells.push((mesh, cell));
        self.next
    }

    fn place_light(&mut self, _: &ArchivedCookedLight, _: Option<&ArchivedCookedBeam>) -> u32 {
        self.next += 1;
        self.lights.push(self.next);
        self.next
    }

    fn place_effect(&mut self, _: &ArchivedCookedEffect) -> u32 {
        self.next += 1;
        self.effects.push(self.next);
        self.next
    }

    fn place_scatter(&mut self, coord: [i32; 2], set: &ArchivedScatterSet) -> u32 {
        self.next += 1;
        self.scatter.push((self.next, coord, set.len()));
        if coord == [0, 0] {
            self.first_tree = set.plants().next().map(|plant| plant.instance.position);
        }
        self.next
    }

    fn remove(&mut self, placed: u32) {
        let before = self.live();
        self.meshes.retain(|&(which, ..)| which != placed);
        self.lights.retain(|&which| which != placed);
        self.effects.retain(|&which| which != placed);
        self.scatter.retain(|&(which, ..)| which != placed);
        assert_eq!(self.live() + 1, before, "{placed} was removed twice, or never placed");
        self.removed += 1;
    }
}

impl Ledger {
    fn live(&self) -> usize {
        self.meshes.len() + self.lights.len() + self.effects.len() + self.scatter.len()
    }

    fn has(&self, mesh: AssetId) -> bool {
        self.meshes.iter().any(|&(_, placed, _)| placed == mesh)
    }
}

fn accept(_: Upload<'_>) -> Result<(), UploadError> {
    Ok(())
}

fn unlimited() -> AssetBudgets {
    AssetBudgets::UNLIMITED
}

fn server_over(zone: SyntheticZone) -> (AssetServer, Arc<MemoryPackSource>) {
    let source = Arc::new(MemoryPackSource::new());
    source.insert(PACK, zone.pack(Vec::new()).unwrap());
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now(PACK).unwrap();
    (server, source)
}

/// 64 m around the focus, with each radius well apart, on a generous budget.
fn settings() -> StreamSettings {
    StreamSettings {
        activate: 64.0,
        load: 96.0,
        release: 128.0,
        budget: StreamBudget { entities: 1_000, micros: 1_000_000, grass_chunks: 8, pace: StreamPace::Clock },
        proxies: false,
        backdrop: true,
        far: true,
    }
}

fn streamer(server: &mut AssetServer, settings: StreamSettings) -> Streamer<u32> {
    let zone: Handle<Zone> = server.load(SyntheticZone::id()).unwrap();
    server.finish(&zone, accept).unwrap();
    Streamer::new(zone, settings)
}

/// A frame of the app: the server's, then the streamer's.
fn frame(streamer: &mut Streamer<u32>, focus: [f32; 3], server: &mut AssetServer, host: &mut Ledger) {
    server.update();
    server.upload(accept);
    streamer.update(focus, server, host);
    // Check the pending list against every active place as the focus and the loads change.
    let mut active = streamer.places.iter().filter(|place| place.want == Want::Active);
    assert_eq!(
        streamer.near_is_loaded(),
        streamer.scanned()
            && active.clone().all(|place| matches!(place.meshes, Meshes::Loaded(_) | Meshes::Failed))
    );
    assert_eq!(streamer.first_cells_in(), streamer.scanned() && active.all(StreamPlace::settled));
}

/// Frames until nothing's left to do.
fn settle(streamer: &mut Streamer<u32>, focus: [f32; 3], server: &mut AssetServer, host: &mut Ledger) {
    let start = Stopwatch::start();
    frame(streamer, focus, server, host);
    while streamer.stats().pending > 0 || streamer.stats().loading > 0 {
        server.wait(Duration::from_millis(1));
        frame(streamer, focus, server, host);
        assert!(start.elapsed() < Duration::from_secs(60), "it stalled: {:?}", streamer.stats());
    }
}

/// How many cells of `zone` lie within `radius` of a focus at `(x, z)`, by their squares.
fn cells_within(zone: SyntheticZone, (x, z): (f32, f32), radius: f32) -> u32 {
    let mut count = 0;
    for cell_x in 0..zone.side {
        for cell_z in 0..zone.side {
            let past = |cell: i32, focus: f32| {
                let start = cell as f32 * zone.cell_size;
                (start - focus).max(focus - (start + zone.cell_size)).max(0.0)
            };
            if past(cell_x, x).hypot(past(cell_z, z)) <= radius {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn what_exists_is_what_the_focus_is_near() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    let focus = [16.0, 0.0, 16.0];
    settle(&mut streamer, focus, &mut server, &mut host);

    let within = cells_within(SMALL, (16.0, 16.0), 64.0);
    assert!(within > 1 && within < 64, "{within}");
    let per_cell = 1 + SMALL.instances + SMALL.lights;
    let stats = streamer.stats();
    assert_eq!(stats.places, 65);
    assert_eq!(stats.active, within + 1, "and the backdrop");
    assert_eq!(stats.entities, within * per_cell + 1);
    assert_eq!(host.live() as u32, stats.entities);
    assert_eq!(host.lights.len() as u32, within * SMALL.lights);
    assert!(host.has(SyntheticZone::backdrop_mesh()));
    assert!(host.has(SyntheticZone::cell_mesh(0, 0)));
    assert!(!host.has(SyntheticZone::cell_mesh(7, 7)));
    // Only instances move: a cell's merged mesh is in the zone's space.
    let instances: Vec<_> =
        host.meshes.iter().filter(|&&(_, mesh, _)| mesh == SyntheticZone::instance_mesh()).collect();
    assert_eq!(instances.len() as u32, within * SMALL.instances);
    assert!(instances.iter().all(|&&(_, _, transform)| transform != Mat4::IDENTITY));
    assert!(
        host.meshes
            .iter()
            .filter(|&&(_, mesh, _)| mesh != SyntheticZone::instance_mesh())
            .all(|&(_, _, transform)| transform == Mat4::IDENTITY)
    );
    // An instance goes where the zone says, whole: position and scale.
    let (_, _, first) = **instances.first().unwrap();
    let (scale, _, position) = first.to_scale_rotation_translation();
    assert_eq!(scale, Vec3::splat(2.0));
    assert_eq!(position.y, 0.0);
    assert!(position.x > 0.0 && position.z > 0.0);
    // Each is placed as part of its cell (M6 J7b), the backdrop as no cell's.
    let cell_of = |mesh| host.cells.iter().find(|&&(placed, _)| placed == mesh).map(|&(_, cell)| cell);
    assert_eq!(cell_of(SyntheticZone::backdrop_mesh()), Some(None));
    assert_eq!(cell_of(SyntheticZone::cell_mesh(0, 0)), Some(Some(InCell { index: 0, proxy: false })));
    let cells: BTreeSet<_> = host.cells.iter().filter_map(|&(_, cell)| Some(cell?.index)).collect();
    assert_eq!(cells.len() as u32, within);
    assert!(
        host.cells.iter().all(|&(mesh, cell)| cell.is_some() != (mesh == SyntheticZone::backdrop_mesh()))
    );
}

/// A cell's proxy (M6 J7b) is placed with the cell, the last of its meshes, marked as its proxy, and only where
/// the settings place proxies: otherwise what streams is what did before there were any.
#[test]
fn a_cells_proxy_is_placed_with_it_where_the_settings_ask() {
    let focus = [16.0, 0.0, 16.0];
    let within = cells_within(SMALL, (16.0, 16.0), 64.0);
    for proxies in [false, true] {
        let source = Arc::new(MemoryPackSource::new());
        source.insert(PACK, SMALL.proxied_pack().unwrap());
        let mut server = AssetServer::new(source, unlimited());
        server.mount_now(PACK).unwrap();
        let mut host = Ledger::default();
        let mut streamer = streamer(&mut server, StreamSettings { proxies, ..settings() });
        settle(&mut streamer, focus, &mut server, &mut host);
        assert_eq!(host.live() as u32, streamer.stats().entities);
        let placed: Vec<u32> = host
            .cells
            .iter()
            .filter_map(|&(_, cell)| cell.filter(|cell| cell.proxy).map(|cell| cell.index))
            .collect();
        let per_cell = 1 + SMALL.instances + SMALL.lights + u32::from(proxies);
        assert_eq!(streamer.stats().entities, within * per_cell + 1, "proxies {proxies}");
        if !proxies {
            assert!(placed.is_empty(), "none placed");
            continue;
        }
        assert_eq!(placed.len() as u32, within, "one a cell");
        for index in placed {
            let cell = |&(_, cell): &(AssetId, Option<InCell>)| cell.is_some_and(|cell| cell.index == index);
            let last = host.cells.iter().rposition(cell).expect("placed");
            assert_eq!(
                host.cells[last],
                (SyntheticZone::instance_mesh(), Some(InCell { index, proxy: true }))
            );
        }
    }
}

/// A zone's far dressing (M6 W22b) is placed where the settings place it, as Mobile-High's do, and neither asked
/// for nor placed where they don't, as Mobile-Low's: one cooked zone, the backdrop's other instance and every
/// cell's the same on both.
#[test]
fn far_dressing_is_placed_only_where_the_settings_ask() {
    let focus = [16.0, 0.0, 16.0];
    let within = cells_within(SMALL, (16.0, 16.0), 64.0);
    let mut placed = Vec::new();
    for far in [true, false] {
        let source = Arc::new(MemoryPackSource::new());
        source.insert(PACK, SMALL.far_pack().unwrap());
        let mut server = AssetServer::new(source, unlimited());
        server.mount_now(PACK).unwrap();
        let mut host = Ledger::default();
        let mut streamer = streamer(&mut server, StreamSettings { far, ..settings() });
        settle(&mut streamer, focus, &mut server, &mut host);
        assert_eq!(host.live() as u32, streamer.stats().entities);
        let per_cell = 1 + SMALL.instances + SMALL.lights;
        let backdrop = 1 + 1 + u32::from(far);
        assert_eq!(streamer.stats().entities, within * per_cell + backdrop, "far {far}");
        let at = |position: [f32; 3]| {
            host.meshes.iter().any(|&(_, mesh, transform)| {
                mesh == SyntheticZone::instance_mesh() && transform.w_axis.truncate() == Vec3::from(position)
            })
        };
        let [kept, dressing] = SyntheticZone::BACKDROP_INSTANCES;
        assert!(at(kept), "far {far}: the backdrop's other instance");
        assert_eq!(at(dressing), far, "far {far}: the far dressing");
        placed.push(host.meshes.len());
    }
    assert_eq!(placed[0], placed[1] + 1, "one fewer, the far dressing");
}

/// A cell's scatter set (M6 G2b) is placed when the focus comes within the activation radius of the cell's
/// square, read in place, and taken out once the focus is past the release radius, with the cell's other
/// entities: the cells with no set place none.
#[test]
fn a_cells_scatter_set_is_placed_and_taken_out_with_its_activation() {
    let source = Arc::new(MemoryPackSource::new());
    source.insert(PACK, SMALL.scattered_pack().unwrap());
    let mut server = AssetServer::new(source, unlimited());
    server.mount_now(PACK).unwrap();
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    let focus = [16.0, 0.0, 16.0];
    settle(&mut streamer, focus, &mut server, &mut host);
    // The sets are of the west half of the square: those within the radius are of its cells there.
    let past = |cell: i32| {
        (cell as f32 * SMALL.cell_size - 16.0).max(16.0 - (cell + 1) as f32 * SMALL.cell_size).max(0.0)
    };
    let within = (0..SMALL.side / 2)
        .flat_map(|x| (0..SMALL.side).map(move |z| (x, z)))
        .filter(|&(x, z)| past(x).hypot(past(z)) <= 64.0)
        .count() as u32;
    assert!(within > 1, "{within}");
    let placed: BTreeSet<[i32; 2]> = host.scatter.iter().map(|&(_, coord, _)| coord).collect();
    assert_eq!(placed.len() as u32, within, "{placed:?}");
    assert!(placed.iter().all(|coord| coord[0] < SMALL.side / 2));
    // Read in place: cell (x, z)'s set holds x + 1 plants.
    assert!(host.scatter.iter().all(|&(_, [x, _], plants)| plants == x as usize + 1));
    let stats = streamer.stats();
    assert_eq!(stats.scatter_sets, within);
    assert_eq!(
        stats.entities,
        cells_within(SMALL, (16.0, 16.0), 64.0) * (1 + SMALL.instances + SMALL.lights) + 1 + within
    );
    assert_eq!(host.live() as u32, stats.entities);

    // Away past the release radius, then back: every set goes, and comes again.
    settle(&mut streamer, FAR, &mut server, &mut host);
    assert!(host.scatter.is_empty(), "{:?}", host.scatter);
    assert_eq!(streamer.stats().scatter_sets, 0);
    settle(&mut streamer, focus, &mut server, &mut host);
    let again: BTreeSet<[i32; 2]> = host.scatter.iter().map(|&(_, coord, _)| coord).collect();
    assert_eq!(again, placed);
    assert_eq!(streamer.stats().total_placed - streamer.stats().total_removed, u64::from(host.live() as u32));
}

#[test]
fn a_stationary_cell_replaces_its_recooked_scatter_after_a_hold() {
    use sapphire_assets::pack::{Codec, PackAsset};
    use sapphire_zone::foliage::{Placed, ScatterInstance};

    let room = SyntheticZone { side: 2, ..SMALL };
    let cook = |trees: u64, x: f32| {
        let (mut assets, foliage) = room.room_foliage(0);
        let id = foliage.cells.iter().find(|cell| cell.coord == [0, 0]).unwrap().scatter;
        let plants = (0..trees)
            .map(|id| Placed {
                id,
                kind: 0,
                instance: ScatterInstance::new([x + id as f32, 0.0, 6.0], 0, 128, 0, 0),
            })
            .collect();
        let bytes = ScatterSet::from_placed([0, 0], plants).to_cooked().unwrap();
        *assets.iter_mut().find(|asset| asset.id == id).unwrap() =
            PackAsset::encode(id, AssetKind::Scatter, Codec::Lz4, &bytes, vec![], 3).unwrap();
        room.dressed_room_pack(0, vec![], assets, |p| p.foliage = Some(foliage)).unwrap()
    };
    let source = Arc::new(MemoryPackSource::new());
    source.insert(PACK, cook(1, 8.0));
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now(PACK).unwrap();
    let zone = server.load::<Zone>(SyntheticZone::room_id(0)).unwrap();
    server.finish(&zone, accept).unwrap();
    let mut streamer = Streamer::new(zone, settings());
    let mut host = Ledger::default();
    let focus = [16.0, 0.0, 16.0];
    settle(&mut streamer, focus, &mut server, &mut host);
    let other = *host.scatter.iter().find(|(_, cell, _)| *cell == [0, 1]).unwrap();
    for (trees, x) in [(3, 8.0), (3, 14.0), (0, 14.0)] {
        streamer.hold(true);
        let previous = host.next;
        let before = server.reload_count();
        source.insert(PACK, cook(trees, x));
        server.remount(PACK).unwrap();
        for _ in 0..10_000 {
            frame(&mut streamer, focus, &mut server, &mut host);
            if server.reload_count() != before {
                break;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        assert_eq!(server.generation(streamer.zone()), 0);
        assert_eq!(host.next, previous, "held");
        streamer.hold(false);
        settle(&mut streamer, focus, &mut server, &mut host);
        assert_eq!(host.next, previous + 1);
        assert!(host.scatter.contains(&other));
        assert!(host.scatter.contains(&(host.next, [0, 0], trees as usize)));
        assert_eq!(host.first_tree, (trees > 0).then_some([x, 0.0, 6.0]));
        assert_eq!(streamer.stats().unready, 0);
    }
}

#[test]
fn a_dense_cell_prefetch_spends_only_the_remaining_allowance_each_frame() {
    let dense = SyntheticZone { instances: 48, ..SMALL };
    let bytes = dense
        .dressed_room_pack(0, vec![], vec![], |presentation| {
            for (instance, cell) in presentation.instances.iter_mut().take(48).zip(&presentation.cells[1..]) {
                instance.mesh = cell.contents.mesh.unwrap();
            }
        })
        .unwrap();
    for budget in [1, 32] {
        let source = Arc::new(MemoryPackSource::new());
        source.insert(PACK, bytes.clone());
        let mut server = AssetServer::new(source, unlimited());
        server.mount_now(PACK).unwrap();
        let zone = server.load::<Zone>(SyntheticZone::room_id(0)).unwrap();
        server.finish(&zone, accept).unwrap();
        let mut settings = settings();
        settings.budget.entities = budget;
        let mut streamer = Streamer::<u32>::new(zone, settings);
        let focus = [16.0, 0.0, 16.0];
        let count = |streamer: &Streamer<u32>| {
            streamer
                .places
                .iter()
                .map(|place| match &place.meshes {
                    Meshes::Asking(meshes) => meshes.len(),
                    Meshes::Loading(loads) | Meshes::Loaded(loads) => loads.meshes.len(),
                    _ => 0,
                })
                .sum::<usize>()
        };
        let mut before = 0;
        for _ in 0..3 {
            streamer.prefetch(focus, &mut server, false);
            let after = count(&streamer);
            assert_eq!(after - before, budget as usize);
            assert!(!streamer.near_is_loaded());
            before = after;
            if budget > 1 {
                break;
            }
        }
        streamer.prefetch(focus, &mut server, true);
        assert!(count(&streamer) >= 49);
        assert!(!streamer.places.iter().any(|place| matches!(place.meshes, Meshes::Asking(_))));
        for _ in 0..10_000 {
            server.update();
            server.upload(accept);
            streamer.prefetch(focus, &mut server, false);
            if streamer.near_is_loaded() {
                break;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        assert!(streamer.near_is_loaded());
    }
}

#[test]
fn the_backdrop_stays_wherever_the_focus_goes() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    settle(&mut streamer, FAR, &mut server, &mut host);
    assert_eq!(streamer.stats().active, 1);
    assert_eq!(host.live(), 1);
    assert!(host.has(SyntheticZone::backdrop_mesh()));
}

/// A zone's props are there for as long as it is, wherever they've been pushed to, each once and in its order. They're
/// back after their zone was taken down.
#[test]
fn a_zones_props_stay_wherever_the_focus_goes() {
    let mesh = SyntheticZone::room_instance_mesh(0);
    let standing = [Vec3::new(1.0, 0.4, 2.0), Vec3::new(200.0, 0.4, 7.0), Vec3::new(-3.0, 0.4, -4.0)];
    let dress = |zone: &mut Zone| {
        let mut props: Vec<_> = standing
            .iter()
            .enumerate()
            .map(|(at, place)| {
                let name = format!("crate_{at}");
                let id = sapphire_core::Name::new(&name).as_u64();
                let prop = CookedProp {
                    id,
                    name,
                    position: place.to_array(),
                    rotation: Quat::IDENTITY.to_array(),
                    shape: PropShape::Sphere { radius: 0.4 },
                    mass: 10.0,
                    light: false,
                    friction: 0.5,
                    restitution: 0.0,
                };
                (prop, CookedPropLook { id, mesh, surface: None })
            })
            .collect();
        props.sort_unstable_by_key(|(prop, _)| prop.id);
        (zone.simulation.props, zone.presentation.props) = props.into_iter().unzip();
    };
    let source = Arc::new(MemoryPackSource::new());
    source.insert(PACK, SMALL.dressed_zone_pack(0, Vec::new(), Vec::new(), dress).unwrap());
    let mut server = AssetServer::new(source, unlimited());
    server.mount_now(PACK).unwrap();
    let zone: Handle<Zone> = server.load(SyntheticZone::room_id(0)).unwrap();
    server.finish(&zone, accept).unwrap();
    let mut streamer = Streamer::new(zone.clone(), settings());
    let mut host = Ledger::default();
    let places = |host: &Ledger| -> Vec<Vec3> {
        let props = host.meshes.iter().filter(|(_, placed, _)| *placed == mesh);
        props.map(|(.., transform)| transform.w_axis.truncate()).collect()
    };
    let in_order: Vec<Vec3> = {
        let zone = server.get(&zone).unwrap();
        zone.simulation.props.iter().map(|prop| Vec3::from(prop.position())).collect()
    };
    for _ in 0..2 {
        settle(&mut streamer, FAR, &mut server, &mut host);
        assert_eq!(places(&host), in_order);
        assert_eq!(host.live(), 1 + 3, "with the backdrop");
        assert!(host.cells.iter().filter(|(placed, _)| *placed == mesh).all(|(_, cell)| cell.is_none()));
        streamer.clear(&mut host);
        assert_eq!(host.live(), 0);
    }
}

#[test]
fn no_frame_goes_past_the_entity_budget_and_the_nearest_comes_first() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let budget = StreamBudget { entities: 5, micros: 1_000_000, grass_chunks: 8, pace: StreamPace::Clock };
    let mut streamer = streamer(&mut server, StreamSettings { budget, ..settings() });
    let focus = [16.0, 0.0, 16.0];
    // Load everything first, so the order is the placing's and not the loads': the streamer places what
    // has landed, and which of a frame's reads lands first is the reader threads', so under load a far
    // cell's could beat a near one's. Held here, each is ready the frame the streamer asks for it.
    let cells = (0..SMALL.side).flat_map(|x| (0..SMALL.side).map(move |z| SyntheticZone::cell_mesh(x, z)));
    let meshes = [SyntheticZone::backdrop_mesh(), SyntheticZone::instance_mesh()].into_iter().chain(cells);
    let _loaded: Vec<Handle<Mesh>> = meshes
        .map(|id| {
            let mesh = server.load(id).unwrap();
            server.finish(&mesh, accept).unwrap();
            mesh
        })
        .collect();
    let mut first_seen: Vec<AssetId> = Vec::new();
    let mut seen = BTreeSet::new();
    let start = Stopwatch::start();
    loop {
        server.update();
        server.upload(accept);
        server.wait(Duration::from_millis(1));
        streamer.update(focus, &mut server, &mut host);
        let stats = streamer.stats();
        assert!(stats.placed <= budget.entities, "{stats:?}");
        for &(_, mesh, _) in &host.meshes {
            if mesh != SyntheticZone::instance_mesh() && seen.insert(mesh) {
                first_seen.push(mesh);
            }
        }
        if stats.pending == 0 && stats.loading == 0 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "{stats:?}");
    }
    let cell_at = |x, z| first_seen.iter().position(|&mesh| mesh == SyntheticZone::cell_mesh(x, z)).unwrap();
    assert_eq!(first_seen[0], SyntheticZone::backdrop_mesh());
    assert!(cell_at(0, 0) < cell_at(1, 1), "{first_seen:?}");
}

#[test]
fn a_budget_of_one_is_slow_and_gets_there() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let budget = StreamBudget { entities: 1, micros: 0, grass_chunks: 8, pace: StreamPace::Clock };
    let mut streamer = streamer(&mut server, StreamSettings { budget, ..settings() });
    let focus = [16.0, 0.0, 16.0];
    settle(&mut streamer, focus, &mut server, &mut host);
    let within = cells_within(SMALL, (16.0, 16.0), 64.0);
    assert_eq!(host.live() as u32, within * (1 + SMALL.instances + SMALL.lights) + 1);
    // And taking it all down, a thing a frame, gets there as well.
    settle(&mut streamer, FAR, &mut server, &mut host);
    assert_eq!(host.live(), 1);
    assert_eq!(streamer.stats().total_placed - streamer.stats().total_removed, 1);
}

/// A budget whose time is spent before a frame starts (M6 fix): paced by the clock, a frame places the one thing it
/// always does and stops; paced by steps, as a counting walk streams, it places up to the entities whatever the
/// time, and the frames it took longer than the time on are still counted.
#[test]
fn paced_by_steps_a_spent_clock_still_places_to_the_entity_limit() {
    let first_frame = |pace| {
        let (mut server, _) = server_over(SMALL);
        let mut host = Ledger::default();
        let budget = StreamBudget { entities: 5, micros: 0, grass_chunks: 8, pace };
        let mut streamer = streamer(&mut server, StreamSettings { budget, ..settings() });
        // Every mesh in first, so what a frame places is the budget's alone and not the reads'.
        let cells =
            (0..SMALL.side).flat_map(|x| (0..SMALL.side).map(move |z| SyntheticZone::cell_mesh(x, z)));
        let meshes =
            [SyntheticZone::backdrop_mesh(), SyntheticZone::instance_mesh()].into_iter().chain(cells);
        let _loaded: Vec<Handle<Mesh>> = meshes
            .map(|id| {
                let mesh = server.load(id).unwrap();
                server.finish(&mesh, accept).unwrap();
                mesh
            })
            .collect();
        frame(&mut streamer, [16.0, 0.0, 16.0], &mut server, &mut host);
        streamer.stats()
    };
    let clock = first_frame(StreamPace::Clock);
    assert_eq!(clock.placed, 1, "{clock:?}");
    let steps = first_frame(StreamPace::Steps);
    assert_eq!(steps.placed, 5, "{steps:?}");
    assert_eq!(steps.over_budget_frames, 1, "reported, not acted on: {steps:?}");
    assert!(
        StreamBudget::DESKTOP.pace == StreamPace::Clock && StreamBudget::MOBILE.pace == StreamPace::Clock
    );
}

#[test]
fn a_walk_across_leaves_nothing_behind_and_lets_go_of_what_it_passed() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let budget = StreamBudget { entities: 8, micros: 1_000_000, grass_chunks: 8, pace: StreamPace::Clock };
    let mut streamer = streamer(&mut server, StreamSettings { budget, ..settings() });
    let width = SMALL.cell_size * SMALL.side as f32;
    let mut position = -200.0;
    while position < width + 200.0 {
        frame(&mut streamer, [position, 0.0, width / 2.0], &mut server, &mut host);
        assert!(streamer.stats().placed <= 8);
        position += 0.5;
    }
    settle(&mut streamer, FAR, &mut server, &mut host);
    assert_eq!(host.live(), 1, "only the backdrop");
    let stats = streamer.stats();
    assert_eq!(stats.total_placed - stats.total_removed, 1);
    assert_eq!((stats.active, stats.loading, stats.loaded, stats.failed), (1, 0, 0, 0));

    // Its handles have gone: everything it passed is unused, a cache, save the backdrop's mesh and its
    // material. What it let go of on the way is still landing, and only then can it be dropped.
    let start = Stopwatch::start();
    while server.stats().loading + server.stats().waiting > 0 {
        server.wait(Duration::from_millis(1));
        server.update();
        server.upload(accept);
        assert!(start.elapsed() < Duration::from_secs(60), "it stalled: {:?}", server.stats());
    }
    let cached = server.stats();
    assert!(cached.unused > 0);
    server.unload_unused();
    server.update();
    let remaining = server.stats();
    assert_eq!(remaining.assets, 3, "the zone, the backdrop and its material: {remaining:?}");
}

#[test]
fn walking_up_and_down_a_radius_doesnt_flap() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    settle(&mut streamer, [16.0, 0.0, 16.0], &mut server, &mut host);
    // Walk away till (7, 0) is just past the radius, then back and forth over the line.
    let start = 7.0 * SMALL.cell_size;
    let line = start - settings().activate;
    settle(&mut streamer, [line, 0.0, 16.0], &mut server, &mut host);
    let (placed, removed) = (streamer.stats().total_placed, streamer.stats().total_removed);
    assert!(host.has(SyntheticZone::cell_mesh(7, 0)));
    for step in 0..200 {
        let across = if step % 2 == 0 { 1.0 } else { -1.0 };
        frame(&mut streamer, [line + across, 0.0, 16.0], &mut server, &mut host);
    }
    assert_eq!(streamer.stats().total_placed, placed);
    assert_eq!(streamer.stats().total_removed, removed);
}

#[test]
fn a_place_that_cant_load_is_counted_and_comes_back_with_its_pack() {
    // A pack with the zone and only some of its meshes: the rest live in a pack that isn't there yet.
    let source = Arc::new(MemoryPackSource::new());
    let zone = SyntheticZone { side: 1, cell_size: 32.0, instances: 0, lights: 0, quads: 1, texture: 0 };
    let whole = zone.pack(Vec::new()).unwrap();
    source.insert(PACK, whole.clone());
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now(PACK).unwrap();
    let handle: Handle<Zone> = server.load(SyntheticZone::id()).unwrap();
    server.finish(&handle, accept).unwrap();
    let mut streamer = Streamer::new(handle.clone(), settings());
    let mut host = Ledger::default();
    settle(&mut streamer, [1.0, 0.0, 1.0], &mut server, &mut host);
    assert_eq!(streamer.stats().active, 2);

    // Pack gone, with the zone's handle holding it: what the streamer holds stays, as a handle does.
    let report = server.unmount(PACK).unwrap();
    assert_eq!(report.unloaded, 0);
    frame(&mut streamer, [1.0, 0.0, 1.0], &mut server, &mut host);
    assert_eq!(streamer.stats().active, 2);

    // Past the release radius its handles go, and with no pack they unload. Coming back, nothing can
    // load the cell, and that's a counted failure rather than a panic. The backdrop keeps what it has.
    settle(&mut streamer, FAR, &mut server, &mut host);
    frame(&mut streamer, FAR, &mut server, &mut host);
    assert_eq!(host.live(), 1);
    server.update();
    settle(&mut streamer, [1.0, 0.0, 1.0], &mut server, &mut host);
    let stats = streamer.stats();
    assert_eq!((stats.failed, stats.active, host.live()), (1, 1, 1), "{stats:?}");

    // It tries once, not every frame: nothing's pending while it's near.
    assert_eq!(stats.pending, 0);
    // And leaving and coming back with the pack mounted heals it.
    settle(&mut streamer, FAR, &mut server, &mut host);
    server.mount_now(PACK).unwrap();
    settle(&mut streamer, [1.0, 0.0, 1.0], &mut server, &mut host);
    assert_eq!((streamer.stats().failed, streamer.stats().active, host.live()), (0, 2, 2));
}

/// A place that failed is tried again where it stands once a pack changes: one whose mesh didn't load, and one
/// whose meshes no pack held.
#[test]
fn a_failed_place_near_the_focus_comes_in_once_a_pack_changes() {
    use sapphire_assets::pack::{Codec, PackAsset};
    let zone = SyntheticZone { side: 1, instances: 0, lights: 0, ..SMALL };
    let (mut server, source) = server_over(zone);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, StreamSettings { backdrop: false, ..settings() });
    let focus = [16.0, 0.0, 16.0];
    while streamer.stats().failed == 0 {
        server.update();
        server.upload(|_| Err("mesh upload refused".into()));
        streamer.update(focus, &mut server, &mut host);
        server.wait(Duration::from_millis(1));
    }
    settle(&mut streamer, focus, &mut server, &mut host);
    assert_eq!((streamer.stats().failed, host.live()), (1, 0), "nothing changed, so it isn't tried again");
    let other = PackAsset::encode(
        SyntheticZone::backdrop_mesh().sub_asset("other"),
        AssetKind::Scatter,
        Codec::Lz4,
        &[0; 16],
        vec![],
        3,
    );
    source.insert(PACK, zone.pack(vec![other.unwrap()]).unwrap());
    server.remount(PACK).unwrap();
    settle(&mut streamer, focus, &mut server, &mut host);
    assert_eq!((streamer.stats().failed, host.live()), (0, 1));

    settle(&mut streamer, FAR, &mut server, &mut host);
    server.unmount(PACK).unwrap();
    server.update();
    settle(&mut streamer, focus, &mut server, &mut host);
    assert_eq!((streamer.stats().failed, host.live()), (1, 0));
    server.mount_now(PACK).unwrap();
    settle(&mut streamer, focus, &mut server, &mut host);
    assert_eq!((streamer.stats().failed, host.live()), (0, 1));
}

#[test]
fn closing_with_cells_active_removes_them_and_the_pack_can_go() {
    let (mut server, source) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    settle(&mut streamer, [16.0, 0.0, 16.0], &mut server, &mut host);
    assert!(host.live() > 1);

    streamer.close(&mut host);
    assert_eq!(host.live(), 0);
    server.update();
    let report = server.unmount(PACK).unwrap();
    assert_eq!(report.held, 0, "{report:?}");
    assert_eq!(server.stats().assets, 0);
    assert!(matches!(server.mount_state(PACK), MountState::Unmounted));
    drop(source);
}

#[test]
fn a_new_version_of_the_zone_starts_over_from_its_cells() {
    let (mut server, source) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    settle(&mut streamer, [16.0, 0.0, 16.0], &mut server, &mut host);
    assert!(host.has(SyntheticZone::cell_mesh(0, 0)));

    // The same IDs, cut differently: more instances in fewer cells, so yesterday's indices are wrong.
    let next = SyntheticZone { side: 2, instances: 5, lights: 0, ..SMALL };
    source.insert(PACK, next.pack(Vec::new()).unwrap());
    server.remount(PACK).unwrap();
    settle(&mut streamer, [16.0, 0.0, 16.0], &mut server, &mut host);
    let start = Stopwatch::start();
    while streamer.stats().places != 5 {
        server.wait(Duration::from_millis(1));
        settle(&mut streamer, [16.0, 0.0, 16.0], &mut server, &mut host);
        assert!(start.elapsed() < Duration::from_secs(30), "{:?}", streamer.stats());
    }
    assert_eq!(host.lights.len(), 0);
    assert_eq!(host.live(), 1 + 4 + 4 * 5);
}

#[test]
fn a_preload_makes_the_first_update_whole_whatever_the_budget() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let budget = StreamBudget { entities: 1, micros: 0, grass_chunks: 8, pace: StreamPace::Clock };
    let mut streamer = streamer(&mut server, StreamSettings { budget, ..settings() });
    let focus = [16.0, 0.0, 16.0];
    streamer.preload(focus, &mut server, accept);
    assert!(streamer.near_is_loaded());
    assert!(!streamer.first_cells_in());
    streamer.update(focus, &mut server, &mut host);
    assert!(streamer.first_cells_in());
    let within = cells_within(SMALL, (16.0, 16.0), 64.0);
    assert_eq!(host.live() as u32, within * (1 + SMALL.instances + SMALL.lights) + 1);
    // The next frame's back on the budget.
    settle(&mut streamer, FAR, &mut server, &mut host);
    streamer.update([16.0, 0.0, 16.0], &mut server, &mut host);
    assert!(streamer.stats().placed <= 1);
}

#[test]
fn an_idle_streamer_does_nothing_and_allocates_nothing_it_can_see() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    let focus = [16.0, 0.0, 16.0];
    settle(&mut streamer, focus, &mut server, &mut host);
    let before = streamer.stats();
    for _ in 0..100 {
        frame(&mut streamer, focus, &mut server, &mut host);
    }
    let after = streamer.stats();
    assert_eq!((after.placed, after.removed, after.pending), (0, 0, 0));
    assert_eq!(after.total_placed, before.total_placed);
    assert_eq!(after.entities, before.entities);
}

#[test]
fn no_mesh_reaches_a_host_before_the_server_says_its_ready() {
    // On a real read path the meshes land frames after they're asked for.
    let (mut server, _) = server_over(SyntheticZone { quads: 16, ..SMALL });
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    let focus = [16.0, 0.0, 16.0];
    streamer.update(focus, &mut server, &mut host);
    assert!(streamer.stats().loading > 0, "{:?}", streamer.stats());
    assert_eq!(host.live(), 0, "asking isn't placing");
    settle(&mut streamer, focus, &mut server, &mut host);
    assert!(host.live() > 0);
}

#[test]
fn shared_dependencies_are_held_once_but_every_instance_is_placed() {
    // The merged mesh makes these input counts 7, 8, 9 and 26.
    for instances in [6, 7, 8, 25] {
        let zone = SyntheticZone { side: 1, instances, lights: 0, ..SMALL };
        let (mut server, _) = server_over(zone);
        let mut streamer = streamer(&mut server, settings());
        let mut host = Ledger::default();
        settle(&mut streamer, [16.0, 0.0, 16.0], &mut server, &mut host);
        let cell = streamer.places.iter().find(|place| place.index == 0).unwrap();
        assert_eq!(
            cell.mesh_ids.as_ref(),
            &[SyntheticZone::cell_mesh(0, 0), SyntheticZone::instance_mesh()],
            "first occurrence order is also the order missing dependencies are diagnosed"
        );
        assert_eq!(
            host.meshes.iter().filter(|(_, mesh, _)| *mesh == SyntheticZone::instance_mesh()).count(),
            instances as usize
        );
        let before = streamer.stats();
        for _ in 0..4 {
            frame(&mut streamer, [16.0, 0.0, 16.0], &mut server, &mut host);
        }
        let after = streamer.stats();
        assert_eq!(
            (after.active, after.loaded, after.loading, after.failed, after.entities, after.pending),
            (before.active, before.loaded, before.loading, before.failed, host.live() as u32, 0)
        );
        streamer.clear(&mut host);
        let cleared = streamer.stats();
        assert_eq!(
            (
                cleared.places,
                cleared.active,
                cleared.loaded,
                cleared.loading,
                cleared.failed,
                cleared.entities,
                cleared.pending
            ),
            (0, 0, 0, 0, 0, 0, 0)
        );
        assert_eq!(host.live(), 0);
    }
}

#[test]
fn preload_after_a_zone_reload_does_not_abandon_existing_entities() {
    let (mut server, source) = server_over(SMALL);
    let mut streamer = streamer(&mut server, settings());
    let mut host = Ledger::default();
    let focus = [16.0, 0.0, 16.0];
    settle(&mut streamer, focus, &mut server, &mut host);
    let before = host.live();
    let next = SyntheticZone { side: 2, instances: 5, lights: 0, ..SMALL };
    source.insert(PACK, next.pack(Vec::new()).unwrap());
    server.remount(PACK).unwrap();
    let timer = Stopwatch::start();
    while ready_generation(streamer.zone(), &server)
        .is_none_or(|generation| streamer.built == Some(generation))
    {
        server.update();
        server.upload(accept);
        server.wait(Duration::from_millis(1));
        assert!(timer.elapsed() < Duration::from_secs(30), "the replacement did not arrive");
    }
    assert_ne!(streamer.built, ready_generation(streamer.zone(), &server));
    streamer.preload(focus, &mut server, accept);
    assert_eq!(host.live(), before, "preload cannot remove entities without a host");
    settle(&mut streamer, focus, &mut server, &mut host);
    assert_eq!(host.live(), 1 + 4 + 4 * 5);
    assert!(host.removed >= before as u64);
}

/// M3 Q3: a camera cut to the far corner of the zone, with the frames before it either asking for the cut's
/// eye ahead or not. Asked, the cut lands on its places placed and no frame is missing any; not asked, the
/// frame of the cut has its view's places still to come, which is what the ask is for.
#[test]
fn a_cut_asked_ahead_lands_on_its_places_and_one_not_asked_misses_them() {
    let (from, to) = ([16.0, 0.0, 16.0], [240.0, 0.0, 240.0]);
    let within = cells_within(SMALL, (240.0, 240.0), 64.0);
    for asked in [false, true] {
        let (mut server, _) = server_over(SMALL);
        let mut host = Ledger::default();
        let budget =
            StreamBudget { entities: 8, micros: 1_000_000, grass_chunks: 8, pace: StreamPace::Clock };
        let mut streamer = streamer(&mut server, StreamSettings { budget, ..settings() });
        settle(&mut streamer, from, &mut server, &mut host);
        assert_eq!(streamer.stats().unready, 0);
        let ahead: &[[f32; 3]] = if asked { &[to] } else { &[] };
        let start = Stopwatch::start();
        loop {
            server.update();
            server.upload(accept);
            server.wait(Duration::from_millis(1));
            streamer.update_ahead(from, ahead, &mut server, &mut host);
            let stats = streamer.stats();
            assert_eq!(stats.unready, 0, "the focus's own places stay while it asks ahead: {stats:?}");
            if stats.pending == 0 && stats.loading == 0 {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "it stalled: {stats:?}");
        }
        assert_eq!(host.has(SyntheticZone::cell_mesh(7, 7)), asked);
        let missed_before = streamer.stats().unready_frames;
        // The cut.
        frame(&mut streamer, to, &mut server, &mut host);
        let stats = streamer.stats();
        if asked {
            assert_eq!((stats.unready, stats.unready_frames), (0, missed_before), "{stats:?}");
            assert!(host.has(SyntheticZone::cell_mesh(7, 7)));
        } else {
            assert!(stats.unready > 0 && stats.unready <= within, "{stats:?}");
            assert_eq!(stats.unready_frames, missed_before + 1);
            assert!(!host.has(SyntheticZone::cell_mesh(7, 7)));
        }
    }
}

/// A hold that comes before the zone is in, as a fight loaded or captured at its start brings: the streamer
/// still brings in what's near the focus, as one never held would, and holds from then on.
#[test]
fn held_before_it_has_caught_up_it_brings_in_the_focus_first() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    streamer.hold(true);
    let focus = [0.0, 0.0, 0.0];
    let start = Stopwatch::start();
    frame(&mut streamer, focus, &mut server, &mut host);
    assert!(!streamer.stats().held, "it hasn't looked yet");
    while !streamer.stats().held {
        server.wait(Duration::from_millis(1));
        frame(&mut streamer, focus, &mut server, &mut host);
        assert!(start.elapsed() < Duration::from_secs(60), "it stalled: {:?}", streamer.stats());
    }
    let stats = streamer.stats();
    assert_eq!(stats.unready, 0, "{stats:?}");
    assert!(stats.total_placed > 0, "{stats:?}");

    // Everything near the focus is placed, as for a streamer never held.
    let (mut fresh_server, _) = server_over(SMALL);
    let mut fresh_host = Ledger::default();
    let mut fresh = self::streamer(&mut fresh_server, settings());
    settle(&mut fresh, focus, &mut fresh_server, &mut fresh_host);
    let placed = |host: &Ledger| host.meshes.iter().map(|&(_, mesh, _)| mesh).collect::<BTreeSet<_>>();
    assert!(placed(&host).is_subset(&placed(&fresh_host)));
    assert!(!placed(&host).is_empty());

    // Caught up, it holds: a walk away asks for nothing.
    let width = SMALL.cell_size * SMALL.side as f32;
    frame(&mut streamer, [width, 0.0, width / 2.0], &mut server, &mut host);
    let held = streamer.stats();
    assert!(held.held, "{held:?}");
    assert_eq!((held.asked, held.placed, held.removed), (0, 0, 0));
}

/// A fight holds its zone (M3 W5): held, a walk across asks for, places and removes nothing, and let go it
/// catches up with where the focus is, as a streamer that had never been held would be.
#[test]
fn held_it_asks_and_places_nothing_and_let_go_it_catches_up() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    let width = SMALL.cell_size * SMALL.side as f32;
    settle(&mut streamer, [0.0, 0.0, 0.0], &mut server, &mut host);
    let (before, live) = (streamer.stats(), host.live());

    streamer.hold(true);
    let mut position = 0.0;
    while position < width {
        frame(&mut streamer, [position, 0.0, width / 2.0], &mut server, &mut host);
        let stats = streamer.stats();
        assert!(stats.held);
        assert_eq!((stats.asked, stats.placed, stats.removed), (0, 0, 0), "at {position}");
        position += 4.0;
    }
    let held = streamer.stats();
    assert_eq!(held.total_asked, before.total_asked);
    assert_eq!((held.total_placed, held.total_removed), (before.total_placed, before.total_removed));
    assert_eq!(host.live(), live);
    assert!(held.held_frames > 0);

    streamer.hold(false);
    let focus = [width, 0.0, width / 2.0];
    settle(&mut streamer, focus, &mut server, &mut host);
    let caught_up = streamer.stats();
    assert!(!caught_up.held);
    assert!(caught_up.total_asked > held.total_asked);

    let (mut fresh_server, _) = server_over(SMALL);
    let mut fresh_host = Ledger::default();
    let mut fresh = self::streamer(&mut fresh_server, settings());
    settle(&mut fresh, focus, &mut fresh_server, &mut fresh_host);
    let placed = |host: &Ledger| host.meshes.iter().map(|&(_, mesh, _)| mesh).collect::<BTreeSet<_>>();
    assert_eq!(placed(&host), placed(&fresh_host), "the same meshes, as if it had never been held");
    assert_eq!(host.lights.len(), fresh_host.lights.len());
}

/// Let go and held again with no update between, as by a fight that starts over inside its trigger, a hold waits for
/// what's near the focus as it is now: what it had caught up with was where the last fight was.
#[test]
fn held_again_before_an_update_it_brings_in_the_new_focus_first() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    let width = SMALL.cell_size * SMALL.side as f32;
    let (near, across) = ([0.0, 0.0, 0.0], [width, 0.0, width]);
    settle(&mut streamer, near, &mut server, &mut host);
    streamer.hold(true);
    frame(&mut streamer, near, &mut server, &mut host);
    assert!(streamer.stats().held);
    let last = SMALL.side - 1;
    let corner = SyntheticZone::cell_mesh(last, last);
    assert!(!host.has(corner), "it's past the release radius");

    streamer.hold(false);
    streamer.hold(true);
    let start = Stopwatch::start();
    frame(&mut streamer, across, &mut server, &mut host);
    assert!(!streamer.stats().held, "it hasn't looked from there yet");
    while !streamer.stats().held {
        server.wait(Duration::from_millis(1));
        frame(&mut streamer, across, &mut server, &mut host);
        assert!(start.elapsed() < Duration::from_secs(60), "it stalled: {:?}", streamer.stats());
    }
    assert!(host.has(corner), "the ground under the focus");
    assert_eq!(streamer.stats().unready, 0, "{:?}", streamer.stats());
}

/// Let go when nothing held it, as when a run starts over with no encounter running, it forgets what it had caught up
/// with too: a hold that follows at once, from the new run's start, waits for what's near there.
#[test]
fn let_go_while_free_and_then_held_it_brings_in_the_new_focus_first() {
    let (mut server, _) = server_over(SMALL);
    let mut host = Ledger::default();
    let mut streamer = streamer(&mut server, settings());
    let width = SMALL.cell_size * SMALL.side as f32;
    settle(&mut streamer, [0.0; 3], &mut server, &mut host);
    let last = SMALL.side - 1;
    let corner = SyntheticZone::cell_mesh(last, last);
    assert!(!host.has(corner), "it's past the release radius");

    streamer.hold(false);
    streamer.hold(true);
    let across = [width, 0.0, width];
    let start = Stopwatch::start();
    frame(&mut streamer, across, &mut server, &mut host);
    assert!(!streamer.stats().held, "it hasn't looked from there yet");
    while !streamer.stats().held {
        server.wait(Duration::from_millis(1));
        frame(&mut streamer, across, &mut server, &mut host);
        assert!(start.elapsed() < Duration::from_secs(60), "it stalled: {:?}", streamer.stats());
    }
    assert!(host.has(corner), "the ground under the focus");
}

/// A pack of [`SMALL`] as room 0 with shelter tiles for `cells` (M6 W6), 4 m texels, every texel 3 m up.
fn sheltered_pack(cells: &[[i32; 2]]) -> Vec<u8> {
    sheltered_pack_without(cells, None)
}

/// The same, with the tile `lost` listed but not in it.
fn sheltered_pack_without(cells: &[[i32; 2]], lost: Option<AssetId>) -> Vec<u8> {
    use sapphire_assets::pack::{Codec, PackAsset};
    use sapphire_zone::shelter::{CookedShelterCell, CookedZoneShelter, shelter_part};
    use sapphire_zone::{CellCoord, Grid};

    let zone = SyntheticZone::room_id(0);
    let grid = Grid { cell_size: SMALL.cell_size };
    let mut extra = Vec::new();
    let mut listed = Vec::new();
    for &[x, z] in cells {
        let id = zone.sub_asset(&shelter_part(CellCoord { x, z }));
        let tile = ShelterTile::rasterize(grid, CellCoord { x, z }, 4.0, |_, _| Some(3.0));
        let bytes = tile.to_cooked().expect("cooks");
        extra.push(
            PackAsset::encode(id, AssetKind::Shelter, Codec::Lz4, &bytes, Vec::new(), 3).expect("encodes"),
        );
        listed.push(CookedShelterCell { coord: [x, z], tile: id });
    }
    listed.sort_unstable_by_key(|cell| cell.coord);
    extra.retain(|asset| Some(asset.id) != lost);
    SMALL
        .dressed_room_pack(0, Vec::new(), extra, |presentation| {
            presentation.shelter = Some(CookedZoneShelter { texel: 4.0, cells: listed });
        })
        .expect("packs")
}

fn sheltered_streamer(cells: &[[i32; 2]]) -> (AssetServer, Streamer<u32>) {
    let source = Arc::new(MemoryPackSource::new());
    source.insert(PACK, sheltered_pack(cells));
    let mut server = AssetServer::new(source, unlimited());
    server.mount_now(PACK).unwrap();
    let zone: Handle<Zone> = server.load(SyntheticZone::room_id(0)).unwrap();
    server.finish(&zone, accept).unwrap();
    (server, Streamer::new(zone, settings()))
}

/// A cell's shelter tile comes in with its meshes and goes with them; a cell without one has none.
#[test]
fn a_cells_shelter_tile_comes_and_goes_with_its_meshes() {
    let (mut server, mut streamer) = sheltered_streamer(&[[0, 0], [1, 0], [7, 7]]);
    let mut host = Ledger::default();
    settle(&mut streamer, [16.0, 0.0, 16.0], &mut server, &mut host);
    // Optional tiles decode independently and never hold up the meshes that settle waits for.
    while server.wait(Duration::from_secs(10)) {}
    let tile = streamer.shelter_tile([0, 0], &server).expect("near the focus: in");
    assert_eq!((tile.coord.map(|value| value.to_native()), tile.side.to_native()), ([0, 0], 8));
    assert_eq!(tile.at(3, 3), sapphire_zone::shelter::encode_height(Some(3.0)));
    assert!(streamer.shelter_tile([1, 0], &server).is_some());
    assert!(streamer.shelter_tile([0, 1], &server).is_none(), "a cell with no tile");
    assert!(streamer.shelter_tile([7, 7], &server).is_none(), "far from the focus: not asked for");

    // Across the zone: the near tiles are let go of with their cells, the far one comes in.
    settle(&mut streamer, [7.5 * 32.0, 0.0, 7.5 * 32.0], &mut server, &mut host);
    while server.wait(Duration::from_secs(10)) {}
    assert!(streamer.shelter_tile([0, 0], &server).is_none(), "let go with its cell");
    assert!(streamer.shelter_tile([7, 7], &server).is_some());
}

/// A zone names a tile of a cell it holds nothing else in where a mesh of the next one reaches it: it comes and goes
/// by that cell's square, holds nothing back, and a zone without such tiles has the places it had.
#[test]
fn a_shelter_tile_of_a_cell_with_nothing_else_streams_by_its_square() {
    let focus = [16.0, 0.0, 16.0];
    let mut host = Ledger::default();
    let (mut server, mut streamer) = sheltered_streamer(&[[0, 0], [1, 0]]);
    settle(&mut streamer, focus, &mut server, &mut host);
    let plain = streamer.stats();

    let mut host = Ledger::default();
    let (mut server, mut streamer) = sheltered_streamer(&[[-1, 0], [0, 0], [1, 0], [8, 7]]);
    settle(&mut streamer, focus, &mut server, &mut host);
    while server.wait(Duration::from_secs(10)) {}
    let tile = streamer.shelter_tile([-1, 0], &server).expect("16 m from the focus: in");
    assert_eq!(tile.coord.map(|value| value.to_native()), [-1, 0]);
    assert!(streamer.shelter_tile([0, 0], &server).is_some());
    assert!(streamer.shelter_tile([8, 7], &server).is_none(), "far from the focus: not asked for");
    assert!(streamer.first_cells_in());
    let stats = streamer.stats();
    assert_eq!((stats.places, plain.places), (67, 65), "two more than the cells and the backdrop");
    assert_eq!((stats.entities, stats.failed, stats.unready), (plain.entities, 0, 0));

    settle(&mut streamer, [7.5 * 32.0, 0.0, 7.5 * 32.0], &mut server, &mut host);
    while server.wait(Duration::from_secs(10)) {}
    assert!(streamer.shelter_tile([-1, 0], &server).is_none(), "let go past the release radius");
    assert!(streamer.shelter_tile([8, 7], &server).is_some());
}

/// A tile no pack held as its cell came in is asked for again where it stands once a pack changes, the cell as it was.
#[test]
fn a_shelter_tile_in_no_pack_comes_with_a_later_one() {
    let tile = SyntheticZone::room_id(0)
        .sub_asset(&sapphire_zone::shelter::shelter_part(sapphire_zone::CellCoord { x: 0, z: 0 }));
    let source = Arc::new(MemoryPackSource::new());
    source.insert(PACK, sheltered_pack_without(&[[0, 0], [1, 0]], Some(tile)));
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now(PACK).unwrap();
    let zone: Handle<Zone> = server.load(SyntheticZone::room_id(0)).unwrap();
    server.finish(&zone, accept).unwrap();
    let mut streamer = Streamer::new(zone, settings());
    let mut host = Ledger::default();
    let focus = [16.0, 0.0, 16.0];
    settle(&mut streamer, focus, &mut server, &mut host);
    while server.wait(Duration::from_secs(10)) {}
    assert!(streamer.shelter_tile([0, 0], &server).is_none(), "in no pack");
    assert!(streamer.shelter_tile([1, 0], &server).is_some());

    let (placed, generation) = (streamer.stats().total_placed, server.generation(streamer.zone()));
    source.insert(PACK, sheltered_pack(&[[0, 0], [1, 0]]));
    server.remount(PACK).unwrap();
    settle(&mut streamer, focus, &mut server, &mut host);
    while server.wait(Duration::from_secs(10)) {}
    assert!(streamer.shelter_tile([0, 0], &server).is_some());
    assert_eq!((streamer.stats().total_placed, streamer.stats().total_removed), (placed, 0));
    assert_eq!(server.generation(streamer.zone()), generation);
}

#[test]
fn prefetch_waits_for_the_last_mesh_then_arrival_waits_for_placement() {
    let (mut server, _) = server_over(SyntheticZone { side: 2, instances: 0, ..SMALL });
    let mut config = StreamSettings { activate: 20.0, load: 20.0, backdrop: false, ..settings() };
    config.budget.entities = 2;
    config.budget.pace = StreamPace::Steps;
    let mut streamer = streamer(&mut server, config);
    // Three active cells, at distances 0, 16 and 20. The first request covers just the nearest two.
    let focus = [12.0, 0.0, 16.0];
    streamer.prefetch(focus, &mut server, false);
    while server.wait(Duration::from_secs(10)) {}
    server.upload(|upload| {
        if upload.id() == SyntheticZone::cell_mesh(0, 0) {
            return Err("mesh upload refused".into());
        }
        Ok(())
    });
    streamer.prefetch(focus, &mut server, false);
    assert!(matches!(streamer.places[0].meshes, Meshes::Failed));
    assert!(matches!(streamer.places[1].meshes, Meshes::Loaded(_)));
    assert!(matches!(streamer.places[2].meshes, Meshes::Loading(_)));
    assert!(!streamer.near_is_loaded());

    let last = server.load::<Mesh>(SyntheticZone::cell_mesh(1, 0)).unwrap();
    server.finish(&last, accept).unwrap();
    streamer.prefetch(focus, &mut server, false);
    assert!(streamer.near_is_loaded());
    assert!(!streamer.first_cells_in());
    let mut host = Ledger::default();
    frame(&mut streamer, focus, &mut server, &mut host);
    assert!(!streamer.first_cells_in(), "only one cell's mesh and light fit");
    frame(&mut streamer, focus, &mut server, &mut host);
    assert!(streamer.first_cells_in());
    assert_eq!((streamer.stats().active, streamer.stats().failed), (2, 1));
}

#[test]
fn prefetch_spends_the_first_request_at_the_arrival_cell() {
    let (mut server, _) = server_over(SyntheticZone { instances: 0, ..SMALL });
    let mut config = settings();
    config.budget.entities = 1;
    config.backdrop = false;
    let mut streamer = streamer(&mut server, config);
    let focus = [240.0, 0.0, 240.0];
    streamer.prefetch(focus, &mut server, false);
    let mut requested = streamer.places.iter().filter(|place| !matches!(place.meshes, Meshes::None));
    assert_eq!(&*requested.next().expect("one request").mesh_ids, &[SyntheticZone::cell_mesh(7, 7)]);
    assert!(requested.next().is_none());
    streamer.prefetch(focus, &mut server, true);
    let active = streamer.places.iter().filter(|place| place.want == Want::Active);
    assert!(active.clone().count() > 1);
    for place in active {
        assert!(!matches!(place.meshes, Meshes::None));
    }
}
