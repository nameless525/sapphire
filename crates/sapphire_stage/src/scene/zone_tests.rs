//! A synthetic zone through the whole stage, on a real renderer: what streaming does to the packet, what
//! a new renderer and a closing zone do to it, and what a walk costs. GPU tests, as the rest of the
//! stage's are.

#![allow(clippy::print_stdout, reason = "with --nocapture, the measurement's report")]

use std::sync::Arc;
use std::time::Duration;

use sapphire_assets::material::{
    AnimeCharacterMaterial, Material, MaterialFamily, MaterialFlags, SkyMaterial,
};
use sapphire_assets::mesh::{
    MaterialSlot, Mesh, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use sapphire_assets::pack::{Codec, PackAsset, write_pack};
use sapphire_assets::probes::{BOUNCE_COEFFICIENTS, BRICK_PROBES, ProbeData, ProbeGrid};
use sapphire_assets::reflections::{ReflectionProbe, ReflectionProbes};
use sapphire_assets::texture::Swizzle;
use sapphire_assets::{
    AssetBudgets, AssetId, AssetKind, AssetServer, LoadPriority, MemoryPackSource, MountState, PackFile,
    PackSource, PipelineKey, ReadDone,
};
use sapphire_livelink::LivePacks;
use sapphire_platform::Os;
use sapphire_render::graph::{FrameGraph, GraphExecutor};
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::{RenderSettings, Renderer};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};
use sapphire_synthetic_zone::SyntheticZone;
use sapphire_time::Stopwatch;
use sapphire_world::streaming::{StreamBudget, StreamPace, StreamSettings};
use sapphire_world::weather::WeatherOverride;
use sapphire_world::weather::lightning::Strike;
use sapphire_zone::grid::CellCoord;
use sapphire_zone::terrain::{
    Control, CookedTerrainCell, CookedTerrainField, CookedTerrainLayer, CookedZoneTerrain, HeightRange,
    LayerTextures as CookedLayerTextures, TerrainLayers, TerrainTile, TileFile,
};
use sapphire_zone::{
    CookedExit, CookedLayerSurface, CookedSurfaceKind, CookedSurfaces, CookedWeatherPlan, WeatherChoice,
    WeatherSlot, Zone, ZoneFog, ZoneFroxels, ZoneWeather, ZoneWind,
};

use super::*;
use crate::bodies::two_hold_hands;
use crate::content::Content;
use crate::extract::RenderMesh;
use crate::orbit::OrbitCamera;

const CHARACTER: AssetId = AssetId::from_bytes([0x77; 16]);
const SKY: AssetId = AssetId::from_bytes([0x78; 16]);
const SIDE: u32 = 64;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const STEM: &str = "synthetic";
const PACK: &str = "zone_synthetic";
/// An asset that's never loaded, there for the keys its row in the pack lists.
const LISTS_KEYS: AssetId = AssetId::from_bytes([0x79; 16]);

/// The pack the rooms' character is in, so that it stays when the room's goes.
const BASE_PACK: &str = "base";

fn room_pack(room: u32) -> String {
    format!("zone_room_{room}")
}

/// The ID of the exit to room `room`.
fn exit_to(room: u32) -> u64 {
    sapphire_core::Name::new(&format!("to_room_{room}")).as_u64()
}

fn room(room: u32) -> ZoneTarget {
    ZoneTarget { zone: SyntheticZone::room_id(room), pack: room_pack(room), arrive: 0 }
}

/// The pipeline key of [`SyntheticZone::foliage_pack`]'s and [`SyntheticZone::room_foliage`]'s plants' meshes.
const FOLIAGE_KEY: PipelineKey = PipelineKey {
    family: MaterialFamily::Foliage,
    flags: MaterialFlags::empty(),
    format: PositionFormat::Float32,
    reflection: false,
};

/// An asset listing `keys`.
fn listing(keys: Vec<PipelineKey>) -> PackAsset {
    listing_as(LISTS_KEYS, keys)
}

/// An asset `id` listing `keys`.
fn listing_as(id: AssetId, keys: Vec<PipelineKey>) -> PackAsset {
    let mut listed =
        PackAsset::encode(id, AssetKind::Mesh, Codec::Lz4, &[0; 64], Vec::new(), 3).expect("an asset");
    listed.pipeline_keys = keys;
    listed
}

/// A cooked triangle with a material of its own, the zone's stage needing a character to stand there.
fn character() -> PackAsset {
    let vertex = |x: f32, y: f32| Vertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        outline_normal: [0.0, 0.0, 1.0],
        uv: [x, y],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    };
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let material =
        Material::from_document(&AnimeCharacterMaterial::default(), &swizzles).expect("a valid material");
    let slot = MaterialSlot::embedded("skin", material);
    let submeshes = vec![Submesh { first_index: 0, index_count: 3, material: 0 }];
    let vertices = [vertex(0.0, 0.0), vertex(1.0, 0.0), vertex(0.0, 1.0)];
    let mesh = Mesh::from_vertices(&vertices, vec![0, 1, 2], submeshes, vec![slot], PositionFormat::Float32);
    let bytes = mesh.to_cooked().expect("it cooks").into_vec();
    PackAsset::encode(CHARACTER, AssetKind::Mesh, Codec::Lz4, &bytes, Vec::new(), 3).expect("it encodes")
}

/// How long after it's asked a [`SlowReads`] read lands: far longer than a frame of [`Walk`] takes.
const SLOW_READ: Duration = Duration::from_millis(30);

/// Packs in memory whose reads land [`SLOW_READ`] after they're asked, each on a thread of its own, as a slow
/// machine's do: what a frame asks for hasn't landed by the next frame unless something waits for it.
struct SlowReads(Arc<MemoryPackSource>);

impl PackSource for SlowReads {
    fn open(&self, name: &str) -> std::io::Result<(PackFile, u64)> {
        self.0.open(name)
    }

    fn read(&self, file: PackFile, offset: u64, len: usize, priority: LoadPriority, done: ReadDone) {
        let late: ReadDone = Box::new(move |result| {
            std::thread::spawn(move || {
                std::thread::sleep(SLOW_READ);
                done(result);
            });
        });
        self.0.read(file, offset, len, priority, late);
    }

    fn close(&self, file: PackFile) {
        self.0.close(file);
    }
}

/// The stage over a synthetic zone in memory, run frame by frame as the app runs it.
struct Walk {
    // Drop order: what lives on the GPU before the device.
    scene: Scene,
    content: Content,
    graph: GraphExecutor,
    renderer: Renderer,
    target: wgpu::Texture,
    gpu: GpuContext,
    /// Where the zone's origin lies, as the scene sees it: minus the first focus.
    start: Vec3,
}

impl Walk {
    fn new(zone: SyntheticZone, settings: StreamSettings, start: Vec3) -> Self {
        Self::listing(zone, settings, start, Vec::new(), None)
    }

    /// As [`Self::new`], with an asset in the zone's pack listing `keys`, and `left_out` left out of what the
    /// zone builds as it opens.
    fn listing(
        zone: SyntheticZone,
        settings: StreamSettings,
        start: Vec3,
        keys: Vec<PipelineKey>,
        left_out: Option<String>,
    ) -> Self {
        let budgets = AssetBudgets::UNLIMITED;
        Self::over(zone, settings, start, budgets, keys, left_out, None)
    }

    /// As [`Self::new`], on a stage that paces its zones by `pace` (M6 fix), over reads that land [`SLOW_READ`]
    /// after they're asked.
    fn paced(zone: SyntheticZone, settings: StreamSettings, start: Vec3, pace: StreamPace) -> Self {
        Self::over(zone, settings, start, AssetBudgets::UNLIMITED, Vec::new(), None, Some(pace))
    }

    fn with_budgets(
        zone: SyntheticZone,
        settings: StreamSettings,
        start: Vec3,
        budgets: AssetBudgets,
    ) -> Self {
        Self::over(zone, settings, start, budgets, Vec::new(), None, None)
    }

    fn over(
        zone: SyntheticZone,
        settings: StreamSettings,
        start: Vec3,
        budgets: AssetBudgets,
        keys: Vec<PipelineKey>,
        left_out: Option<String>,
        paced: Option<StreamPace>,
    ) -> Self {
        let pack = zone.pack(vec![character(), listing(keys)]).expect("a pack");
        Self::opening(pack, settings, start, budgets, left_out, paced)
    }

    /// As [`Self::new`], over [`SyntheticZone::foliage_pack`]'s zone, its plants in the foliage field (M6 G2d).
    fn foliage(zone: SyntheticZone, settings: StreamSettings, start: Vec3) -> Self {
        let pack = zone.foliage_pack(vec![character(), listing(vec![FOLIAGE_KEY])]).expect("a pack");
        Self::opening(pack, settings, start, AssetBudgets::UNLIMITED, None, None)
    }

    /// As [`Self::foliage`], over [`SyntheticZone::far_foliage_pack`]'s zone, with its far trees (M6 W16c).
    fn far_foliage(zone: SyntheticZone, settings: StreamSettings, start: Vec3) -> Self {
        let pack = zone.far_foliage_pack(vec![character(), listing(vec![FOLIAGE_KEY])]).expect("a pack");
        Self::opening(pack, settings, start, AssetBudgets::UNLIMITED, None, None)
    }

    /// The stage with the zone in `pack` open, its first focus at `start`, its zones paced by `paced` over
    /// [`SlowReads`] where it says.
    fn opening(
        pack: Vec<u8>,
        settings: StreamSettings,
        start: Vec3,
        budgets: AssetBudgets,
        left_out: Option<String>,
        paced: Option<StreamPace>,
    ) -> Self {
        let source = Arc::new(MemoryPackSource::new());
        source.insert(PACK, pack);
        let mut walk = match paced {
            None => Self::standing(source, PACK, budgets, left_out),
            Some(pace) => {
                let mut walk = Self::standing(SlowReads(source), PACK, budgets, left_out);
                walk.content.set_stream_pace(pace);
                walk
            }
        };
        let opened = ZoneStage::open(
            &mut walk.content,
            SyntheticZone::id(),
            STEM,
            start,
            settings,
            &mut walk.renderer,
            &walk.gpu,
        );
        walk.scene.open_zone(opened.expect("the zone"), &mut walk.content).expect("installed");
        walk.start = start;
        walk.look_from(start);
        walk
    }

    /// The stage with nothing open, its character in `pack`.
    fn standing(
        source: impl PackSource + 'static,
        pack: &str,
        budgets: AssetBudgets,
        left_out: Option<String>,
    ) -> Self {
        let live_packs = Arc::new(LivePacks::new(source));
        let mut server = AssetServer::new(live_packs.clone(), budgets);
        server.mount_now(pack).expect("the pack");
        let character = server.load_with(CHARACTER, LoadPriority::Critical).expect("loading");
        let mut content = Content::over_server(server, CHARACTER, character, SKY, live_packs);
        content.leave_out_of_zones(left_out);
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let mut renderer = Renderer::new(&gpu, FORMAT, RenderSettings::default()).expect("renderer");
        let (mesh, bounds) = content.character(&mut renderer, &gpu).expect("the character");
        let mut scene = Scene::with_character(mesh, bounds, false);
        // It holds still, so that what a packet changes is the zone's.
        let character = scene.character;
        scene.ecs.world_mut().entity_mut(character).remove::<Turntable>();
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let graph = GraphExecutor::new();
        let mut walk = Self { scene, content, graph, renderer, target, gpu, start: Vec3::ZERO };
        walk.look_from(Vec3::ZERO);
        walk
    }

    /// The stage with nothing open, and `rooms` zones to go between in packs of their own, each with an exit
    /// to the next, the last's to the first, marked `prefetch`.
    fn rooms(zone: SyntheticZone, rooms: u32, budgets: AssetBudgets, keys: Vec<PipelineKey>) -> Self {
        let source = Arc::new(MemoryPackSource::new());
        source.insert(BASE_PACK, write_pack(vec![character()]).expect("a pack"));
        for room in 0..rooms {
            let next = (room + 1) % rooms;
            let exit = CookedExit {
                id: exit_to(next),
                name: format!("to_room_{next}"),
                to: SyntheticZone::room_id(next),
                pack: room_pack(next),
                arrive: 0,
                prefetch: true,
            };
            let extra = vec![listing_as(LISTS_KEYS.sub_asset(&format!("room/{room}")), keys.clone())];
            source.insert(&room_pack(room), zone.room_pack(room, vec![exit], extra).expect("a pack"));
        }
        Self::standing(source, BASE_PACK, budgets, None)
    }

    /// As [`Self::rooms`], each room dressed by its `looks` entry (M5 M6), with no listed keys.
    fn dressed_rooms(zone: SyntheticZone, looks: &[RoomLook], budgets: AssetBudgets) -> Self {
        Self::dressed_rooms_in(Arc::new(MemoryPackSource::new()), zone, looks, budgets)
    }

    /// As [`Self::dressed_rooms`], its packs in `source`, where a test may write a room's again.
    fn dressed_rooms_in(
        source: Arc<MemoryPackSource>,
        zone: SyntheticZone,
        looks: &[RoomLook],
        budgets: AssetBudgets,
    ) -> Self {
        source.insert(BASE_PACK, write_pack(vec![character()]).expect("a pack"));
        for (room, look) in (0..looks.len() as u32).zip(looks) {
            source.insert(&room_pack(room), dressed_room(zone, room, looks.len() as u32, look));
        }
        Self::standing(source, BASE_PACK, budgets, None)
    }

    /// Puts the camera at about `place`, in the zone's space.
    fn look_from(&mut self, place: Vec3) {
        *self.scene.camera_mut() = OrbitCamera::fitting(place - self.start, (0.5, 0.5));
    }

    /// One frame as the app runs it. Returns how many instances and how many lights its packet changed
    /// and removed, how many lights it has, and what the content's uploads and the renderer's prepare
    /// took and did.
    fn frame(&mut self) -> Frame {
        self.frame_seeing(|_| {})
    }

    /// [`Self::frame`], showing `see` its packet before it's prepared.
    fn frame_seeing(&mut self, see: impl FnOnce(&FramePacket)) -> Frame {
        let before = self.renderer.stats();
        let stopwatch = Stopwatch::start();
        self.content.update(&mut self.renderer, &self.gpu);
        let uploads = stopwatch.elapsed();
        let grew = self.renderer.stats().buffer_growths != before.buffer_growths;
        self.scene.follow_content(&mut self.content, &mut ());
        self.scene.step();
        let packet = self.scene.frame_packet(1.0, Some((SIDE, SIDE)), &mut ());
        see(packet);
        let mut frame = Frame {
            changed: packet.instances.changed.len(),
            removed: packet.instances.removed.len(),
            unfading: packet.instances.unfading.len(),
            lights: packet.lights.len(),
            uploads,
            grew,
            ..Frame::default()
        };
        let stopwatch = Stopwatch::start();
        self.renderer.prepare(&self.gpu, packet);
        frame.prepare = stopwatch.elapsed();
        frame.rebuilt = self.renderer.stats().draw_list_builds != before.draw_list_builds;
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target).expect("a view and a target");
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        self.scene.end_frame();
        // A surface's present holds a game to a few frames in flight. With none, a CPU device falls as
        // far behind as the queue lets it, and what's on its way back through those frames fills the pool.
        self.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        frame
    }

    /// One frame as [`Self::frame`] draws it, read back.
    fn pixels(&mut self) -> Vec<u8> {
        let readback = crate::readback::Readback::new(&self.gpu, SIDE, SIDE);
        self.content.update(&mut self.renderer, &self.gpu);
        self.scene.follow_content(&mut self.content, &mut ());
        self.scene.step();
        let packet = self.scene.frame_packet(1.0, Some((SIDE, SIDE)), &mut ());
        self.renderer.prepare(&self.gpu, packet);
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target).expect("a view and a target");
        readback.record(&mut graph, target);
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        self.scene.end_frame();
        readback.read(&self.gpu).expect("its pixels")
    }

    /// Frames until what's been let go of has gone from the renderer: what's left is what the scene
    /// draws and what the server still holds.
    fn drain(&mut self) {
        for _ in 0..1_000 {
            self.frame();
            if self.renderer.stats().retiring == 0 {
                return;
            }
            self.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        }
        panic!("it never drained: {:?}", self.renderer.stats().retiring);
    }

    /// The textures that live on the GPU, ours and the renderer's.
    fn gpu_textures(&self) -> usize {
        let report = self.gpu.instance().raw().generate_report().expect("a wgpu-core backend");
        report.hub.textures.num_kept_from_user
    }

    /// How many entities draw a mesh: before the first frame, those the scene has of its own.
    fn drawing(&mut self) -> usize {
        let world = self.scene.ecs.world_mut();
        world.query::<&RenderMesh>().iter(world).count()
    }

    /// Frames until the streamer has nothing left to do, totting them up.
    fn settle(&mut self) -> Frame {
        let mut total = Frame::default();
        for _ in 0..10_000 {
            let frame = self.frame();
            total.changed += frame.changed;
            total.removed += frame.removed;
            total.unfading += frame.unfading;
            total.lights = frame.lights;
            let stats = self.scene.stream_stats().expect("a zone is open");
            if stats.pending == 0 && stats.loading == 0 {
                // What it just spawned is in the next packet.
                let last = self.frame();
                total.changed += last.changed;
                total.removed += last.removed;
                total.unfading += last.unfading;
                return total;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        panic!("it stalled: {:?}", self.scene.stream_stats());
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Frame {
    changed: usize,
    removed: usize,
    /// Those said to never fade near the eye.
    unfading: usize,
    lights: usize,
    uploads: Duration,
    prepare: Duration,
    /// The uploads grew a buffer.
    grew: bool,
    /// Prepare rebuilt the draw list.
    rebuilt: bool,
}

/// What a trip took, and what it holds once it's over.
#[derive(Clone, Copy, Debug)]
struct Trip {
    /// From asking to the zone being ready to arrive in.
    load: Duration,
    frames: u32,
    /// The longest frame's content update, while it loaded.
    worst_upload: Duration,
    pool: PoolTrip,
    /// Over the arrival's frames (M6 E4): the most reflection probes one composed, and how many read the set shown
    /// as still made.
    probes: (u32, u32),
}

/// What the mesh pool did over a trip's arrival (M5 D9).
#[derive(Clone, Copy, Debug)]
struct PoolTrip {
    /// Its capacity as the zone was ready to arrive in: the last zone's and what's come of the new one.
    before: u64,
    /// The most its buffers held from there to the arrival's end, those replaced and still read among them.
    peak: u64,
    /// Frames from arriving until [`Scene::zone_arrived`].
    frames: u32,
}

impl Walk {
    /// Goes to `to`, as someone under a wipe waits for it: a zone already coming goes on from where it's got.
    fn trip(&mut self, to: u32, settings: StreamSettings) -> Trip {
        self.scene.prefetch_zone(room(to), settings);
        self.scene.hurry_zone(room(to).zone);
        let stopwatch = Stopwatch::start();
        let mut frames = 0;
        let mut worst_upload = Duration::ZERO;
        while self.scene.zone_load(room(to).zone) != ZoneLoad::Ready {
            assert_eq!(
                std::mem::discriminant(&self.scene.zone_load(room(to).zone)),
                std::mem::discriminant(&ZoneLoad::Waiting),
                "{:?}",
                self.scene.zone_load(room(to).zone),
            );
            worst_upload = worst_upload.max(self.frame().uploads);
            frames += 1;
            assert!(frames < 100_000, "it never came");
            std::thread::sleep(Duration::from_micros(100));
        }
        let before = self.renderer.stats().mesh_pool_capacity;
        let mut trip = Trip {
            load: stopwatch.elapsed(),
            frames,
            worst_upload,
            pool: PoolTrip { before, peak: before, frames: 0 },
            probes: (0, 0),
        };
        let arrived = self.scene.arrive_in_zone(room(to).zone, &mut self.content).expect("it's ready");
        if let Some(left) = arrived.left {
            let report = left.expect("the last zone's pack unmounts");
            assert_eq!(report.cancelled, 0, "{report:?}");
        }
        for _ in 0..1_000 {
            if self.scene.zone_arrived(&self.content) {
                break;
            }
            self.frame();
            let stats = self.renderer.stats();
            trip.pool.peak = trip.pool.peak.max(stats.mesh_pool_capacity + stats.mesh_pool.retired);
            trip.pool.frames += 1;
            trip.probes.0 = trip.probes.0.max(stats.ambient.composed_probes);
            trip.probes.1 += u32::from(stats.ambient.probes_making);
        }
        let pool = self.renderer.stats().mesh_pool;
        assert!(self.scene.zone_arrived(&self.content), "{:?}, {pool:?}", self.scene.stream_stats());
        self.scene.end_arrival(&mut self.content);
        trip
    }

    /// What's left of a trip's cost, once what it let go of has gone.
    fn holds(&mut self) -> TripHolds {
        self.settle();
        self.drain();
        let (server, _) = self.content.streaming_parts();
        let resident = server.stats().resident.iter().sum();
        let stats = self.renderer.stats();
        TripHolds {
            resident,
            meshes: stats.meshes,
            mesh_pool_bytes: stats.mesh_pool_bytes,
            mesh_pool_capacity: stats.mesh_pool_capacity,
            materials: stats.materials,
            material_bytes: stats.material_bytes,
            texture_bytes: self.content.texture_bytes(),
            gpu_textures: self.gpu_textures(),
        }
    }
}

/// What being in a place holds: the same on each visit, or a trip's leaking.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TripHolds {
    /// The server's cooked bytes.
    resident: u64,
    meshes: u32,
    mesh_pool_bytes: u64,
    /// What the pool's buffers hold (M5 D9): a trip gives the last place's room back.
    mesh_pool_capacity: u64,
    materials: u32,
    material_bytes: u64,
    texture_bytes: u64,
    gpu_textures: usize,
}

/// What a room looks like (M5 M6): the hours its probe grid was baked under, if it has one, whether it names a
/// sky material and the look-dev day, and its air.
#[derive(Clone, Default)]
struct RoomLook {
    grid: Option<Vec<f32>>,
    /// Its grid has more bricks than a renderer lights ([`too_large_grid`]).
    grid_too_large: bool,
    sky: bool,
    day: bool,
    /// Its light rigs' document text, if it names any.
    rigs: Option<&'static str>,
    wind: Option<ZoneWind>,
    weather: Option<ZoneWeather>,
    fog: Option<ZoneFog>,
    /// Its weather plan (M6 W8a).
    weather_plan: Option<CookedWeatherPlan>,
    /// Its atmosphere volumes (M6 V1).
    atmosphere: sapphire_zone::CookedAtmosphere,
    /// Its wind volumes (M6 Y1b).
    wind_volumes: Vec<sapphire_zone::CookedWindVolume>,
    /// It has a pond with a drawn surface (M6 W3b).
    water: bool,
    /// Its pond is frozen (M6 V6): it draws as ice.
    frozen: bool,
    /// In place of a pond, a river with a fall ([`falls`], after M6 Z3's review): its surface drawn as the pond's.
    falls: bool,
    /// In place of a pond, the nature zone's river round its fall on that zone's own land there, as its terrain
    /// ([`nature_falls`]; M6 Z3 found the reach's end over a hollow there).
    nature_falls: bool,
    /// Its pond names a water material its pack doesn't hold (M6 H7's review): a layout with its water fails to
    /// mount partway.
    lost_material: bool,
    /// The water material a [`Self::lost_material`] pond names is in its pack after all: whole, or cut short.
    found_material: Option<bool>,
    /// Its crowd's posts, if it has a crowd (M5 C10); none stands for a section that doesn't read.
    #[cfg(feature = "dev")]
    crowd: Option<Option<u32>>,
    /// Someone of its crowd's walks past its posts, along +Z ([`WALKS_FROM`]).
    #[cfg(feature = "dev")]
    walker: bool,
    /// Its crowd's one mesh is in no pack.
    #[cfg(feature = "dev")]
    lost_cast: bool,
    /// How many joints its crowd's one mesh and skeleton have besides their first ones.
    #[cfg(feature = "dev")]
    cast_joints: usize,
    /// How many reflection probes it has, if any (M6 E4): one key each, at [`REFLECTION_SIZE`].
    reflections: Option<u32>,
    /// Its fog volumes (M6 V2).
    fog_volumes: Vec<sapphire_zone::CookedFogVolume>,
    /// Every light has a beam (M6 V10): half strength, 3 m long.
    beams: bool,
    /// It has [`SyntheticZone::room_foliage`]'s plants (M6 G2d).
    foliage: bool,
    /// The grid, sky material, reflection probes and terrain it names are in no pack.
    lost_names: bool,
    /// Its tree's impostor atlas is in no pack.
    lost_atlas: bool,
    /// Its tree's impostor atlas doesn't read.
    bad_atlas: bool,
    /// All its [`Self::terrain`] is the second layer.
    rock: bool,
    /// Its [`Self::terrain`] stands a metre up at its cell's first sample.
    spike: bool,
    /// Its [`Self::terrain`] is all one kind of ground: its second layer names none.
    one_kind: bool,
    /// Its foliage has its tree alone, the grass kind left out: the same sets, cooked with another foliage.
    tree_alone: bool,
    /// Its foliage doesn't read.
    bad_foliage: bool,
    /// Its grass kind's mesh doesn't read.
    bad_grass: bool,
    /// Its grass kind's mesh is in no pack.
    lost_grass: bool,
    /// With its plants, its far trees ([`SyntheticZone::room_far_trees`], M6 W16c).
    far_trees: bool,
    /// Its far trees named but in no pack (a stale or partial cook): a trip to it warns and arrives.
    far_trees_unpacked: bool,
    /// It stands on terrain, one cell of it, whose `surfaces` name a kind for its second layer (M6 W13c).
    terrain: bool,
    /// Its terrain tile fails to decode after the rest of the room has loaded.
    bad_tile: bool,
    /// Its ground takes a print (M6 V7): one kind, `grass`, whose print is a boot's, all its ground; on its
    /// `terrain`, the second layer's kind, `stone`, takes it instead, and the terrain's own, `grass`, none.
    prints: bool,
    /// Its air lit in froxels (M6 V14a).
    froxels: Option<ZoneFroxels>,
    /// A roof [`ROOF_HEIGHT`] up over the −X half of its first cell, in its shelter tiles of 1 m texels (M6 W6).
    roof: bool,
    /// Its own ambience's motes (M6 V9), by the name of a stateless effect of the world's library.
    motes: Option<&'static str>,
    /// An effect of the world's library it places in its backdrop, looped, all day (M6 N9), by name: 2 m from its
    /// stand toward its pond's corner, a metre up.
    placed: Option<&'static str>,
    /// Its ambience's one bed, all over it, by its cue (M6 U7): no cue a pack holds, so nothing reads it.
    bed: Option<AssetId>,
}

/// How high a room's [`RoomLook::roof`] stands.
const ROOF_HEIGHT: f32 = 3.0;

/// The rooms' reflection probes' size, texels a side: the least a cook makes.
const REFLECTION_SIZE: u32 = sapphire_assets::reflections::MIN_SIZE;

/// Where a room's walker starts from ([`RoomLook::walker`]).
#[cfg(feature = "dev")]
const WALKS_FROM: [f32; 3] = [4.0, 0.0, 4.0];

/// The look-dev day, which a room may name as its own.
const LOOKDEV_DAY: &str = include_str!("../../../../content/lookdev/lookdev_day.ron");

/// The look-dev light rigs, which a room may name as its own.
const LOOKDEV_RIGS: &str = include_str!("../../../../content/lookdev/lookdev_light_rigs.ron");

impl RoomLook {
    fn grid_id(room: u32) -> AssetId {
        SyntheticZone::room_id(room).sub_asset("probes")
    }

    fn sky_id(room: u32) -> AssetId {
        SyntheticZone::room_id(room).sub_asset("sky")
    }

    /// Room `room`'s pond's drawn surface (M6 W3b).
    fn water_id(room: u32) -> AssetId {
        SyntheticZone::room_id(room).sub_asset("water")
    }

    /// The water material room `room`'s pond names where it's [`Self::lost_material`], in no pack.
    fn lost_material_id(room: u32) -> AssetId {
        SyntheticZone::room_id(room).sub_asset("water material")
    }

    /// Room `room`'s foliage without its grass kind ([`Self::tree_alone`]).
    fn tree_alone(room: u32) -> sapphire_zone::foliage::Foliage {
        use sapphire_zone::foliage::{CookedFoliageKind, Foliage, FoliageModel, ImpostorAtlas};
        let tree = CookedFoliageKind {
            id: sapphire_core::Name::new("tree").as_u64(),
            name: "tree".to_owned(),
            model: FoliageModel::Tree(SyntheticZone::room_foliage_mesh(room, 0)),
            grass: false,
            vine: false,
            impostor: Some(ImpostorAtlas::of(SyntheticZone::room_foliage_id(room), "tree")),
            shed: None,
            palettes: 0,
        };
        Foliage { kinds: vec![tree], grass: String::new() }
    }

    fn reflections_id(room: u32) -> AssetId {
        SyntheticZone::room_id(room).sub_asset("reflections")
    }

    /// Room `room`'s terrain's layer table and its one tile (M6 W13c).
    fn terrain_ids(room: u32) -> (AssetId, AssetId) {
        let zone = SyntheticZone::room_id(room);
        (zone.sub_asset("terrain.layers"), zone.sub_asset("terrain.0.0"))
    }

    /// A room's terrain (M6 W13c): one cell at the zone's origin, flat at 0, its −X half the first of two layers and
    /// its +X half the second, each a white texel, as `look` changes them; and its field, which the simulation stands
    /// on. With [`Self::nature_falls`], its heights are the nature zone's land from [`NATURE_CORNER`] as its tiles hold
    /// them (M6 Z3's fall on its own land).
    fn terrain(cell_size: f32, look: &Self) -> (TerrainLayers, TerrainTile, CookedTerrainField) {
        use sapphire_synthetic_zone::nature::land;
        let side = cell_size as u32 + 1;
        let mut file = TileFile::filled(side, Control::default(), [255; 4], 0, [0, 0]);
        for j in 0..side {
            for i in if look.rock { 0 } else { side / 2 }..side {
                let index = file.index_of(i, j);
                file.control[index] = Control { base: 1, ..Control::default() }.pack();
            }
        }
        let range = if look.nature_falls {
            for j in 0..side {
                for i in 0..side {
                    let index = file.index_of(i, j);
                    let at = [NATURE_CORNER[0] + i as f32, NATURE_CORNER[1] + j as f32];
                    file.heights[index] = land::quantize(land::height(at));
                }
            }
            land::HEIGHTS
        } else {
            HeightRange { min: 0.0, max: 1.0 }
        };
        if look.spike {
            file.heights[0] = u16::MAX;
        }
        let field = CookedTerrainField::of_tiles(side, range, [(CellCoord { x: 0, z: 0 }, &file)]);
        let tile = TerrainTile::of(CellCoord { x: 0, z: 0 }, file, 1, [range.min, range.max], None);
        // A format the renderer reads, so a stage draws it (M6 W14c: a layout of the room stands it).
        let texels = |count: usize| CookedLayerTextures {
            format: sapphire_assets::texture::TextureFormat::Rgba8UnormSrgb.vk_format(),
            width: 1,
            height: 1,
            levels: 1,
            swizzle: *b"rgba",
            layers: vec![vec![255; 4]; count],
        };
        let layer = |name: &str| CookedTerrainLayer {
            name: name.to_owned(),
            albedo: AssetId::from_bytes([0x7a; 16]),
            normal: AssetId::from_bytes([0x7b; 16]),
            tiling: 4.0,
            low_color: [1.0; 3],
            mean: [1.0; 3],
        };
        let layers = TerrainLayers {
            layers: vec![layer("meadow"), layer("rock")],
            low: vec![0, 1],
            material: None,
            albedo: texels(2),
            normal: texels(2),
        };
        (layers, tile, field)
    }

    /// `count` probes 4 m apart along a room's middle, each in a box of its own, black and shut to the sky.
    fn reflection_probes(count: u32) -> ReflectionProbes {
        let probe = |index: u32| {
            let x = 4.0 * index as f32;
            ReflectionProbe {
                name: format!("probe {index}"),
                position: [x, 1.5, 0.0],
                parallax_min: [x - 2.0, 0.0, -2.0],
                parallax_max: [x + 2.0, 3.0, 2.0],
            }
        };
        ReflectionProbes {
            size: REFLECTION_SIZE,
            key_hours: vec![12.0],
            probes: (0..count).map(probe).collect(),
            texels: vec![0; count as usize * ReflectionProbes::cube_len(REFLECTION_SIZE)],
        }
    }

    /// The bytes of keys `probes` of the rooms' probes hold on a desktop renderer: six layers of one key each.
    fn reflection_key_bytes(probes: u32) -> u64 {
        u64::from(probes) * 6 * u64::from(REFLECTION_SIZE * REFLECTION_SIZE) * 8
    }

    /// Room `room`'s assets for this look, and what its presentation says of it.
    fn assets(&self, zone: SyntheticZone, room: u32) -> (Vec<PackAsset>, impl FnOnce(&mut Zone) + use<>) {
        let mut assets = Vec::new();
        if let Some(hours) = &self.grid {
            let grid = if self.grid_too_large { too_large_grid(hours) } else { probe_grid(hours) };
            let bytes = grid.to_cooked().expect("a grid").into_vec();
            let grid = Self::grid_id(room);
            assets.push(
                PackAsset::encode(grid, AssetKind::ProbeGrid, Codec::Lz4, &bytes, Vec::new(), 3).unwrap(),
            );
        }
        if self.sky {
            let swizzles = [Swizzle::IDENTITY; SkyMaterial::TEXTURE_SLOTS.len()];
            let sky = Material::from_document(&SkyMaterial::default(), &swizzles).expect("a sky material");
            let bytes = sky.to_cooked().expect("it cooks").into_vec();
            let id = Self::sky_id(room);
            assets
                .push(PackAsset::encode(id, AssetKind::Material, Codec::Lz4, &bytes, Vec::new(), 3).unwrap());
        }
        let frozen = self.frozen;
        let pond = if self.nature_falls {
            Some(nature_falls())
        } else if self.falls {
            Some(falls())
        } else {
            self.water.then(|| pond(frozen))
        };
        if let Some((_, mesh)) = &pond {
            let bytes = mesh.to_cooked().expect("a water mesh").into_vec();
            let id = Self::water_id(room);
            assets.push(
                PackAsset::encode(id, AssetKind::WaterMesh, Codec::Lz4, &bytes, Vec::new(), 3).unwrap(),
            );
        }
        #[cfg(feature = "dev")]
        if let Some(posts) = self.crowd {
            use sapphire_zone::ambient::{ANYONE, CookedCastMember, CookedPost, CookedWalk};
            let (mut cast, mesh, graph) = crate::content::tests::crowd(self.cast_joints);
            cast.retain(|asset| !self.lost_cast || asset.id != mesh);
            assets.extend(cast);
            let joint = |index: u32| format!("joint {index}");
            let member = CookedCastMember {
                name: "someone".to_owned(),
                mesh,
                head: joint(1),
                feet: [joint(2), joint(3)],
            };
            let post = |index: u32| CookedPost {
                name: format!("post {index}"),
                position: [8.0 + index as f32, 0.0, 8.0],
                yaw: 0.0,
                cast: ANYONE,
                gestures: Vec::new(),
                every: [5.0, 6.0],
                greets: (index == 0).then(|| "handshake".to_owned()),
            };
            let walk = CookedWalk {
                name: "past the posts".to_owned(),
                points: vec![WALKS_FROM, [WALKS_FROM[0], 0.0, WALKS_FROM[2] + 8.0]],
                closed: false,
                pace: 1.0,
                cast: ANYONE,
                count: 1,
            };
            let posts = posts.map(|posts| (0..posts).map(post).collect());
            let bytes = posts.map_or_else(
                || vec![0; 64],
                |posts| {
                    let crowd = sapphire_zone::Ambient {
                        seed: 1,
                        graph,
                        cast: vec![member],
                        posts,
                        walks: if self.walker { vec![walk] } else { Vec::new() },
                    };
                    crowd.to_cooked().expect("a crowd").into_vec()
                },
            );
            let id = SyntheticZone::room_id(room).sub_asset(sapphire_zone::AMBIENT_PART);
            assets
                .push(PackAsset::encode(id, AssetKind::Ambient, Codec::Lz4, &bytes, Vec::new(), 3).unwrap());
        }
        if let Some(whole) = self.found_material {
            let water = sapphire_assets::material::WaterMaterial::default();
            let swizzles = [Swizzle::IDENTITY; sapphire_assets::material::WaterMaterial::TEXTURE_SLOTS.len()];
            let material = Material::from_document(&water, &swizzles).expect("a water material");
            let bytes = material.to_cooked().expect("it cooks").into_vec();
            let bytes = if whole { &bytes[..] } else { &[0; 64] };
            let id = Self::lost_material_id(room);
            assets
                .push(PackAsset::encode(id, AssetKind::Material, Codec::Lz4, bytes, Vec::new(), 3).unwrap());
        }
        if let Some(count) = self.reflections {
            let bytes = Self::reflection_probes(count).to_cooked().expect("it cooks").into_vec();
            let id = Self::reflections_id(room);
            assets.push(
                PackAsset::encode(id, AssetKind::ReflectionProbes, Codec::Lz4, &bytes, Vec::new(), 3)
                    .unwrap(),
            );
        }
        let foliage = self.foliage.then(|| {
            let (mut plants, foliage) = zone.room_foliage(room);
            if self.tree_alone {
                let id = foliage.foliage;
                let bytes = Self::tree_alone(room).to_cooked().expect("a foliage").into_vec();
                *plants.iter_mut().find(|asset| asset.id == id).expect("the room's foliage") =
                    PackAsset::encode(id, AssetKind::Foliage, Codec::Lz4, &bytes, Vec::new(), 3).unwrap();
            }
            if self.bad_foliage {
                let id = foliage.foliage;
                *plants.iter_mut().find(|asset| asset.id == id).expect("the room's foliage") =
                    PackAsset::encode(id, AssetKind::Foliage, Codec::None, &[0; 64], Vec::new(), 0).unwrap();
            }
            if self.bad_grass {
                let id = SyntheticZone::room_foliage_mesh(room, 1);
                *plants.iter_mut().find(|asset| asset.id == id).expect("the room's grass") =
                    PackAsset::encode(id, AssetKind::Mesh, Codec::None, &[0; 64], Vec::new(), 0).unwrap();
            }
            if self.lost_grass {
                plants.retain(|asset| asset.id != SyntheticZone::room_foliage_mesh(room, 1));
            }
            let atlas = SyntheticZone::room_foliage_id(room);
            let atlas = sapphire_zone::foliage::ImpostorAtlas::of(atlas, "tree").albedo;
            if self.lost_atlas {
                plants.retain(|asset| asset.id != atlas);
            }
            if self.bad_atlas {
                *plants.iter_mut().find(|asset| asset.id == atlas).expect("the room's atlas") =
                    PackAsset::encode(atlas, AssetKind::Texture, Codec::None, &[0; 64], Vec::new(), 0)
                        .unwrap();
            }
            assets.extend(plants);
            // Its plants' meshes' key, listed as a cook lists every mesh's in its pack.
            let listed = LISTS_KEYS.sub_asset(&format!("foliage/{room}"));
            assets.push(listing_as(listed, vec![FOLIAGE_KEY]));
            foliage
        });
        let far_trees = (self.foliage && self.far_trees).then(|| {
            let (far, id) = zone.room_far_trees(room);
            if !self.far_trees_unpacked {
                assets.push(far);
            }
            id
        });
        let terrain = (self.terrain || self.nature_falls).then(|| {
            let (layers, tile, field) = Self::terrain(SMALL.cell_size, self);
            let (layers_id, tile_id) = Self::terrain_ids(room);
            let bytes = layers.to_cooked().expect("a table").into_vec();
            assets.push(
                PackAsset::encode(layers_id, AssetKind::TerrainLayers, Codec::Lz4, &bytes, Vec::new(), 3)
                    .unwrap(),
            );
            let bytes = if self.bad_tile { vec![0; 4] } else { tile.to_cooked().expect("a tile").into_vec() };
            assets.push(
                PackAsset::encode(tile_id, AssetKind::TerrainTile, Codec::Lz4, &bytes, Vec::new(), 3)
                    .unwrap(),
            );
            let side = tile.side;
            let drawn = CookedZoneTerrain {
                layers: layers_id,
                spacing: 1.0,
                side,
                height_min: field.height_min,
                height_max: field.height_max,
                cells: vec![CookedTerrainCell { coord: [0, 0], tile: tile_id }],
            };
            (drawn, field)
        });
        let roof = self.roof.then(|| {
            use sapphire_zone::shelter::{CookedShelterCell, CookedZoneShelter, ShelterTile, shelter_part};
            let cell = CellCoord { x: 0, z: 0 };
            let grid = sapphire_zone::Grid { cell_size: SMALL.cell_size };
            let half = f64::from(SMALL.cell_size) / 2.0;
            let tile =
                ShelterTile::rasterize(grid, cell, 1.0, |x, _| (x < half).then_some(f64::from(ROOF_HEIGHT)));
            let id = SyntheticZone::room_id(room).sub_asset(&shelter_part(cell));
            let bytes = tile.to_cooked().expect("a tile");
            assets
                .push(PackAsset::encode(id, AssetKind::Shelter, Codec::Lz4, &bytes, Vec::new(), 3).unwrap());
            CookedZoneShelter { texel: 1.0, cells: vec![CookedShelterCell { coord: [0, 0], tile: id }] }
        });
        if self.lost_names {
            let lost = [
                Self::grid_id(room),
                Self::sky_id(room),
                Self::reflections_id(room),
                Self::terrain_ids(room).0,
            ];
            assets.retain(|asset| !lost.contains(&asset.id));
        }
        let look = self.clone();
        let dress = move |zone: &mut Zone| {
            zone.presentation.foliage = foliage;
            zone.presentation.shelter = roof;
            zone.presentation.far_trees = far_trees;
            if let Some((drawn, field)) = terrain {
                zone.simulation.terrain = Some(field);
                zone.presentation.terrain = Some(drawn);
                // Its second layer is stone, the rest the zone's terrain's one kind: grass. With prints, the
                // stone takes one.
                let kind = |name: &str, print| CookedSurfaceKind { name: name.to_owned(), print };
                zone.presentation.surfaces = Some(CookedSurfaces {
                    kinds: vec![kind("grass", None), kind("stone", look.prints.then_some(GRASS_PRINT))],
                    colliders: Vec::new(),
                    terrain: Some(0),
                    layers: if look.one_kind {
                        Vec::new()
                    } else {
                        vec![CookedLayerSurface { layer: 1, surface: 1 }]
                    },
                });
            }
            if let Some((volume, _)) = pond {
                zone.presentation.water.push(sapphire_zone::CookedWaterSurface {
                    id: volume.id,
                    material: look.lost_material.then(|| Self::lost_material_id(room)),
                    probe: None,
                    shore_margin: 0.5,
                    mesh: Some(Self::water_id(room)),
                    river: None,
                });
                zone.simulation.water.push(volume);
            }
            let presentation = &mut zone.presentation;
            presentation.probes = look.grid.as_ref().map(|_| Self::grid_id(room));
            presentation.sky = look.sky.then(|| Self::sky_id(room));
            presentation.reflections = look.reflections.map(|_| Self::reflections_id(room));
            presentation.day = look.day.then(|| LOOKDEV_DAY.to_owned());
            presentation.rigs = look.rigs.map(str::to_owned);
            presentation.wind = look.wind;
            presentation.weather = look.weather;
            presentation.fog = look.fog;
            presentation.weather_plan.clone_from(&look.weather_plan);
            presentation.atmosphere.clone_from(&look.atmosphere);
            presentation.wind_volumes.clone_from(&look.wind_volumes);
            presentation.fog_volumes.clone_from(&look.fog_volumes);
            presentation.froxels = look.froxels;
            if let Some(effect) = look.motes {
                let ambience = sapphire_zone::Ambience {
                    effect: effect.to_owned(),
                    motes: 200,
                    hours: None,
                    shuns: Vec::new(),
                    reach: 0.0,
                };
                let id = SyntheticZone::room_id(room).sub_asset("ambience");
                presentation.ambience = sapphire_zone::CookedZoneAmbience {
                    kinds: vec![sapphire_zone::CookedAmbienceKind { id, ambience }],
                    zone: Some(0),
                    volumes: Vec::new(),
                };
            }
            if let Some(cue) = look.bed {
                presentation.sounds = sapphire_zone::CookedZoneSounds {
                    beds: vec![sapphire_zone::sounds::CookedSoundBed {
                        id: sapphire_core::Name::new("bed").as_u64(),
                        name: "bed".to_owned(),
                        position: [0.0; 3],
                        shape: sapphire_zone::ZoneShape::Sphere { radius: 200.0 },
                        edge: 0.0,
                        cue,
                        hours: None,
                    }],
                    ..sapphire_zone::CookedZoneSounds::default()
                };
            }
            if let Some(effect) = look.placed {
                presentation.effects = vec![sapphire_zone::CookedEffect {
                    cell: None,
                    effect: effect.to_owned(),
                    // Between the stand and the pond, where `Walk::play_what_it_starts` looks.
                    position: [2.0, 1.0, 2.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    hours: None,
                    looped: true,
                }];
            }
            if look.beams {
                presentation.beams = (0..presentation.lights.len() as u32)
                    .map(|light| sapphire_zone::CookedBeam {
                        light,
                        length: 3.0,
                        radius: 0.1,
                        softness: 0.6,
                        strength: 0.5,
                    })
                    .collect();
            }
            if look.prints && !look.terrain {
                presentation.surfaces = Some(CookedSurfaces {
                    kinds: vec![CookedSurfaceKind { name: "grass".to_owned(), print: Some(GRASS_PRINT) }],
                    colliders: Vec::new(),
                    terrain: Some(0),
                    layers: Vec::new(),
                });
            }
        };
        (assets, dress)
    }
}

/// Room `room`'s pack of `rooms`, dressed by `look`, with an exit to the next, the last's to the first, marked
/// `prefetch`.
fn dressed_room(zone: SyntheticZone, room: u32, rooms: u32, look: &RoomLook) -> Vec<u8> {
    let next = (room + 1) % rooms;
    let exit = CookedExit {
        id: exit_to(next),
        name: format!("to_room_{next}"),
        to: SyntheticZone::room_id(next),
        pack: room_pack(next),
        arrive: 0,
        prefetch: true,
    };
    let (extra, dress) = look.assets(zone, room);
    zone.dressed_zone_pack(room, vec![exit], extra, dress).expect("a pack")
}

/// A pond 8 m across at the room's corner, half a metre up, and its drawn surface: one triangle over it and a
/// 4 m texel's info texture (M6 W3b); `frozen`, its surface ice (M6 V6).
fn pond(frozen: bool) -> (sapphire_zone::CookedWaterVolume, sapphire_zone::WaterMesh) {
    use sapphire_zone::water::{InfoTexture, WaterVertex};
    let shape = sapphire_zone::WaterShape::Lake {
        outline: vec![[4.0, 4.0], [12.0, 4.0], [12.0, 12.0], [4.0, 12.0]],
        height: 0.5,
    };
    let (bounds_min, bounds_max) = shape.bounds();
    let volume = sapphire_zone::CookedWaterVolume {
        id: sapphire_core::Name::new("pond").as_u64(),
        name: "pond".to_owned(),
        shape,
        surface: if frozen {
            sapphire_zone::WaterSurface::Frozen
        } else {
            sapphire_zone::WaterSurface::Liquid
        },
        swim: !frozen,
        bounds_min,
        bounds_max,
    };
    let vertex = |x: f32, z: f32| WaterVertex { position: [x, 0.5, z], uv: [x, z] };
    let mesh = sapphire_zone::WaterMesh {
        body: volume.id,
        kind: sapphire_zone::WaterKind::Lake,
        vertices: vec![vertex(4.0, 4.0), vertex(12.0, 4.0), vertex(12.0, 12.0)],
        indices: vec![0, 1, 2],
        bounds_min: [4.0, 0.5, 4.0],
        bounds_max: [12.0, 0.5, 12.0],
        info: InfoTexture {
            origin: [4.0, 4.0],
            texel: 4.0,
            width: 2,
            height: 2,
            flow_scale: 0.0,
            texels: vec![sapphire_zone::water::drawn::texel(1.0, -32.0, [0.0; 2]); 4],
        },
    };
    (volume, mesh)
}

/// A river along z = 8 with a fall at x = 28 to 29, 5 m down from its upper reach to its lower, at 0 m, and its
/// drawn surface: one triangle over its lower reach (after M6 Z3's review). The stage's twin's `falls` shape, moved
/// into the room.
fn falls() -> (sapphire_zone::CookedWaterVolume, sapphire_zone::WaterMesh) {
    use sapphire_zone::water::{InfoTexture, RiverPoint, WaterVertex};
    let point = |x: f32, y: f32, speed| RiverPoint { at: [x, y, 8.0], width: 4.0, speed };
    let shape = sapphire_zone::WaterShape::River {
        points: vec![
            point(8.0, 5.0, 1.0),
            point(28.0, 5.0, 2.0),
            point(29.0, 0.0, 2.0),
            point(40.0, 0.0, 1.0),
        ],
    };
    let (bounds_min, bounds_max) = shape.bounds();
    let volume = sapphire_zone::CookedWaterVolume {
        id: sapphire_core::Name::new("falls").as_u64(),
        name: "falls".to_owned(),
        shape,
        surface: sapphire_zone::WaterSurface::Liquid,
        swim: true,
        bounds_min,
        bounds_max,
    };
    let vertex = |x: f32, z: f32| WaterVertex { position: [x, 0.0, z], uv: [x, z] };
    let mesh = sapphire_zone::WaterMesh {
        body: volume.id,
        kind: sapphire_zone::WaterKind::River,
        vertices: vec![vertex(28.0, 6.0), vertex(40.0, 6.0), vertex(40.0, 10.0)],
        indices: vec![0, 1, 2],
        bounds_min: [28.0, 0.0, 6.0],
        bounds_max: [40.0, 0.0, 10.0],
        info: InfoTexture {
            origin: [28.0, 4.0],
            texel: 4.0,
            width: 3,
            height: 2,
            flow_scale: 0.0,
            texels: vec![sapphire_zone::water::drawn::texel(1.0, -32.0, [0.0; 2]); 6],
        },
    };
    (volume, mesh)
}

/// Where a room's [`RoomLook::nature_falls`] stands in the nature zone: its origin's `(x, z)` there, 16 m west and
/// 12 m north of the fall's lip, so its first cell holds the lip, the step, the reach's last metres and the pool.
const NATURE_CORNER: [f32; 2] = [210.0, -440.0];

/// The nature zone's river moved into a room by [`NATURE_CORNER`] (M6 Z3's fall on its own land), and its drawn
/// surface: one triangle over its plunge pool, as [`falls`] draws its own.
fn nature_falls() -> (sapphire_zone::CookedWaterVolume, sapphire_zone::WaterMesh) {
    use sapphire_zone::water::{InfoTexture, WaterVertex};
    let [x, z] = NATURE_CORNER;
    let body = sapphire_synthetic_zone::nature::water()
        .into_iter()
        .find(|body| matches!(body.shape, sapphire_zone::WaterShape::River { .. }))
        .expect("the nature zone's river");
    let sapphire_zone::WaterShape::River { mut points } = body.shape else { unreachable!() };
    for point in &mut points {
        point.at = [point.at[0] - x, point.at[1], point.at[2] - z];
    }
    let shape = sapphire_zone::WaterShape::River { points };
    let (bounds_min, bounds_max) = shape.bounds();
    let volume = sapphire_zone::CookedWaterVolume {
        id: sapphire_core::Name::new("nature falls").as_u64(),
        name: "nature falls".to_owned(),
        shape,
        surface: sapphire_zone::WaterSurface::Liquid,
        swim: true,
        bounds_min,
        bounds_max,
    };
    let vertex = |x: f32, z: f32| WaterVertex { position: [x, -0.5, z], uv: [x, z] };
    let mesh = sapphire_zone::WaterMesh {
        body: volume.id,
        kind: sapphire_zone::WaterKind::River,
        vertices: vec![vertex(14.0, 14.0), vertex(22.0, 14.0), vertex(22.0, 22.0)],
        indices: vec![0, 1, 2],
        bounds_min: [14.0, -0.5, 14.0],
        bounds_max: [22.0, -0.5, 22.0],
        info: InfoTexture {
            origin: [12.0, 12.0],
            texel: 4.0,
            width: 3,
            height: 3,
            flow_scale: 0.0,
            texels: vec![sapphire_zone::water::drawn::texel(1.0, -32.0, [0.0; 2]); 9],
        },
    };
    (volume, mesh)
}

/// `count` atmosphere volumes, spheres of 4 m 8 m apart along +X from the room's middle, each lifting the
/// exposure, cooked.
fn atmosphere(count: usize) -> sapphire_zone::CookedAtmosphere {
    let volumes: Vec<String> = (0..count)
        .map(|at| {
            let x = 16.0 + 8.0 * at as f32;
            format!(r#"(name: "lift_{at}", position: ({x:?}, 0.0, 16.0), shape: Sphere(radius: 4.0), look: "lift_day.ron", blend: 2.0)"#)
        })
        .collect();
    let document = sapphire_zone::ZoneDocument::from_ron(&format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0), volumes: [{}]))"#,
        volumes.join(", ")
    ))
    .expect("a zone");
    let lift =
        r#"(type: "sapphire::world::TodTimeline", version: 1, data: (keys: [(time: 0.0, exposure: 3.0)]))"#;
    let geometry = sapphire_zone::ZoneGeometry { volume_looks: vec![lift.to_owned()], ..Default::default() };
    document.cook(geometry).expect("cooks").presentation.atmosphere
}

/// `count` draughts, spheres of 4 m 8 m apart along +X from the room's middle, each blowing at its own speed
/// along +Z, cooked (M6 Y1b).
fn draughts(count: usize) -> Vec<sapphire_zone::CookedWindVolume> {
    let volumes: Vec<String> = (0..count)
        .map(|at| {
            let (x, speed) = (16.0 + 8.0 * at as f32, 1.0 + at as f32);
            format!(
                r#"(name: "draught_{at}", position: ({x:?}, 0.0, 16.0), shape: Sphere(radius: 4.0), kind: Directional(velocity: (0.0, 0.0, {speed:?})))"#
            )
        })
        .collect();
    let document = sapphire_zone::ZoneDocument::from_ron(&format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0), wind_volumes: [{}]))"#,
        volumes.join(", ")
    ))
    .expect("a zone");
    document.cook(sapphire_zone::ZoneGeometry::default()).expect("cooks").presentation.wind_volumes
}

/// `count` mists, spheres of 4 m 8 m apart along +X from the room's middle, each a little denser than the last,
/// cooked (M6 V2).
fn mists(count: usize) -> Vec<sapphire_zone::CookedFogVolume> {
    let volumes: Vec<String> = (0..count)
        .map(|at| {
            let (x, density) = (16.0 + 8.0 * at as f32, 0.01 * (1 + at) as f32);
            format!(
                r#"(id: "mist_{at}", name: "mist_{at}", position: ({x:?}, 0.0, 16.0), shape: Sphere(radius: 4.0), density: {density:?})"#
            )
        })
        .collect();
    let document = sapphire_zone::ZoneDocument::from_ron(&format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), fog_volumes: [{}]))"#,
        volumes.join(", ")
    ))
    .expect("a zone");
    document.cook(sapphire_zone::ZoneGeometry::default()).expect("cooks").presentation.fog_volumes
}

/// A one-brick probe grid baked under `hours`, every probe open, its light all the same.
fn probe_grid(hours: &[f32]) -> ProbeGrid {
    let probes = BRICK_PROBES as usize;
    // 0.5 and about 0.1 as half floats.
    let (half, tenth) = (0x3800_u16, 0x2e66_u16);
    ProbeGrid {
        origin: [0.0; 3],
        spacing: 2.0,
        bricks: [1, 1, 1],
        brick_table: vec![0],
        brick_probes: (0..BRICK_PROBES).collect(),
        key_hours: hours.to_vec(),
        visibility_coefficients: 4,
        visibility: vec![half; probes * 4],
        bounce: vec![tenth; probes * hours.len() * BOUNCE_COEFFICIENTS as usize],
        probe_data: vec![ProbeData { free: [ProbeData::FULL; 6], valid: true }.to_bits(); probes],
    }
}

/// [`probe_grid`]'s probes over so many bricks that relighting them takes more workgroups than a dispatch holds.
fn too_large_grid(hours: &[f32]) -> ProbeGrid {
    let bricks = [256, 256, 1];
    let count = bricks[0] * bricks[1];
    ProbeGrid {
        bricks,
        brick_table: (0..count).collect(),
        brick_probes: (0..count).flat_map(|_| 0..BRICK_PROBES).collect(),
        ..probe_grid(hours)
    }
}

/// A boot's print that the snow fills (M6 V7), the rooms' grass's where a room's ground takes one.
const GRASS_PRINT: sapphire_zone::Print = sapphire_zone::Print {
    shape: 0,
    shade: [0.8, 0.82, 0.76],
    lifetime: 90.0,
    refill: sapphire_zone::Refill::Snow,
};

/// The stage's content over one room dressed by `look` (pack `zone_room_0`, stem `room_0`), with no renderer: what
/// a load declares is read off the zone alone.
fn content_over_room(look: &RoomLook) -> Content {
    let source = Arc::new(MemoryPackSource::new());
    source.insert(BASE_PACK, write_pack(vec![character()]).expect("a pack"));
    source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, look));
    let live_packs = Arc::new(LivePacks::new(source));
    let mut server = AssetServer::new(live_packs.clone(), AssetBudgets::UNLIMITED);
    server.mount_now(BASE_PACK).expect("the pack");
    let character = server.load_with(CHARACTER, LoadPriority::Critical).expect("loading");
    Content::over_server(server, CHARACTER, character, SKY, live_packs)
}

/// `--footprints off` is off (M6 V7, a fix after its second review): a zone whose ground takes a print declares the
/// footprints' pipeline (and so their atlas) as it loads, unless the stage lays none; a zone whose ground takes none
/// never.
#[test]
fn a_zone_whose_ground_takes_a_print_declares_footprints_unless_they_are_off() {
    let printing = RoomLook { prints: true, ..RoomLook::default() };
    let declares = |look: &RoomLook, off: bool| {
        let mut content = content_over_room(look);
        if off {
            content.without_footprints();
        }
        content.zone_pipelines("room_0").expect("its pipelines").footprints
    };
    assert!(declares(&printing, false), "its grass takes a print");
    assert!(!declares(&printing, true), "off, nothing of them");
    assert!(!declares(&RoomLook::default(), false), "ground that takes none");
}

/// The zone walk's character prints by the layer under each step (M6 V7 on W13c's layer kinds, after its second
/// review): on terrain whose rock layer's kind takes a print and whose own kind, the meadow's, takes none, a step on
/// the rock prints and one on the meadow doesn't; with no layers read, every step is on the terrain's one kind and
/// prints nothing.
#[test]
fn the_zone_walks_prints_go_by_the_layer_under_each_step() {
    let look = RoomLook { terrain: true, prints: true, ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, &look));
    let mut server = AssetServer::new(Arc::new(LivePacks::new(source)), AssetBudgets::UNLIMITED);
    server.mount_now(&room_pack(0)).expect("the room's pack");
    let zone = server.load_with::<Zone>(SyntheticZone::room_id(0), LoadPriority::Critical).expect("loading");
    let read = server.finish_cpu(&zone, &|| Duration::from_secs(30)).expect("it loads");
    let presentation = &read.view().presentation;
    let (_, tile, _) = RoomLook::terrain(SMALL.cell_size, &RoomLook::default());
    let cooked = tile.to_cooked().expect("a tile");
    let layers = sapphire_zone::GroundLayers::of_tiles([TerrainTile::read(&cooked).expect("it reads")]);
    let layers = layers.expect("one tile");
    // The cell's west half is the meadow, its east half the rock.
    let size = SMALL.cell_size;
    let (meadow, rock) = (Vec3::new(0.25 * size, 0.0, 0.5 * size), Vec3::new(0.75 * size, 0.0, 0.5 * size));
    assert!(takes_prints(presentation));
    let prints = zone::terrain_prints(presentation, Some(&layers)).expect("its ground names kinds");
    assert_eq!(prints(rock), Some(GRASS_PRINT), "the rock's kind's");
    assert_eq!(prints(meadow), None, "the meadow's takes none");
    let one_kind = zone::terrain_prints(presentation, None).expect("its ground names kinds");
    assert_eq!((one_kind(rock), one_kind(meadow)), (None, None), "no layers read: the terrain's one kind");
}

#[test]
fn a_stand_rejects_bad_walk_speeds_before_selecting_a_rail() {
    let mut content = content_over_room(&RoomLook::default());
    let mut scene = Scene::new([[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
    for speed in [f32::NAN, f32::INFINITY, -6.0] {
        let show = ZoneShow {
            stem: "room_0",
            at: "16, 0, 16, 0",
            walk: Some(("rail", speed)),
            settings: small_settings(),
            pose: RenderPose::default(),
            figure: scene.figure(),
        };
        let Err(error) = scene.begin_stand_in_zone(show, &mut content) else { panic!("accepted {speed}") };
        assert!(error.to_string().contains("walk speed"), "{error}");
        assert_eq!(scene.zone_walked(), None);
    }
}

/// A zone closed with no arrival lets its prints go (M6 V7, after its second review): they lay on its ground, and
/// nothing of them is declared after it.
#[test]
fn closing_a_zone_clears_its_prints() {
    let mut content = content_over_room(&RoomLook::default());
    let mut scene = Scene::new([[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
    scene.zone_air.prints = true;
    let grass = sapphire_zone::GroundKind {
        terrain: false,
        name: sapphire_core::Name::new("grass"),
        print: Some(GRASS_PRINT),
    };
    let footfall = Footfall::on(Some(&grass), Vec3::new(0.5, 0.0, -1.0), 0.0, Vec3::Y).expect("a print");
    scene.offer_footfall(footfall);
    assert_eq!(scene.frame_packet(1.0, Some((1, 1)), &mut ()).stamps.len(), 1);
    assert!(scene.may_print());
    assert!(scene.close_zone(&mut content).is_none(), "nothing was open to give back");
    assert!(scene.frame_packet(1.0, Some((1, 1)), &mut ()).stamps.is_empty(), "gone with the zone");
    assert!(!scene.may_print(), "nor declared");
}

/// How many groups there are.
fn groups(scene: &mut Scene) -> usize {
    scene.joins().expect("somebody has held somebody").groups_mut().groups().len()
}

/// Whoever has hold of each other in a zone hasn't in the next, and that hold's key names nothing there.
#[test]
fn a_zone_trip_ends_every_hold() {
    let mut content = content_over_room(&RoomLook::default());
    let mut scene = Scene::new([[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
    let hold = two_hold_hands(&mut scene);
    assert_eq!(groups(&mut scene), 1);
    assert!(scene.close_zone(&mut content).is_none(), "nothing was open to give back");
    assert_eq!(groups(&mut scene), 0);
    assert!(!scene.let_go(hold) && scene.hold_events().is_empty());
}

/// A little of everything, near enough to see all at once.
const SMALL: SyntheticZone =
    SyntheticZone { side: 4, cell_size: 32.0, instances: 2, lights: 1, quads: 2, texture: 0 };

/// A zone's far dressing (M6 W22b) streams on every tier but Mobile-Low, by the shipped table's switch, so one
/// mobile cook gives Mobile-High its far rocks and landmarks and Mobile-Low none.
#[test]
fn every_tier_but_mobile_low_streams_far_dressing() {
    for tier in TierId::ALL {
        let render = TierTable::shipped().get(tier).render_settings();
        let settings = stream_settings(tier, &render);
        assert_eq!(settings.far, tier != TierId::MobileLow, "{tier}");
        let phone = matches!(tier, TierId::MobileHigh | TierId::MobileLow);
        let cook = if phone { StreamSettings::MOBILE } else { StreamSettings::DESKTOP };
        assert_eq!(settings.activate, cook.activate, "{tier}: one cook's radii for both phones");
    }
}

fn small_settings() -> StreamSettings {
    StreamSettings {
        activate: 32.0,
        load: 48.0,
        release: 64.0,
        budget: StreamBudget { entities: 1_000, micros: 1_000_000, grass_chunks: 8, pace: StreamPace::Clock },
        proxies: false,
        backdrop: true,
        far: true,
    }
}

#[test]
#[ignore = "needs a GPU"]
fn opening_a_gridless_zone_releases_the_previous_grid() {
    let looks = [RoomLook { grid: Some(vec![6.0]), ..RoomLook::default() }, RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    for (index, grid) in [(0, true), (1, false)] {
        let next = ZoneStage::open(
            &mut walk.content,
            room(index).zone,
            &format!("room_{index}"),
            Vec3::ZERO,
            small_settings(),
            &mut walk.renderer,
            &walk.gpu,
        )
        .expect("replacement loaded");
        walk.scene.open_zone(next, &mut walk.content).expect("replacement installed");
        walk.frame();
        assert_eq!(walk.content.zone_probe_grid().is_some(), grid);
        assert_eq!(!walk.content.probe_hours().is_empty(), grid);
        assert_eq!(walk.renderer.stats().ambient.grid, grid);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn replacing_a_zone_does_not_orphan_its_entities_or_unmount_its_new_handles() {
    let mut walk = Walk::new(SyntheticZone::SMALL, StreamSettings::DESKTOP, Vec3::ZERO);
    walk.settle();
    let drawing = walk.drawing();
    for _ in 0..4 {
        let hold = two_hold_hands(&mut walk.scene);
        let next = ZoneStage::open(
            &mut walk.content,
            SyntheticZone::id(),
            STEM,
            Vec3::ZERO,
            StreamSettings::DESKTOP,
            &mut walk.renderer,
            &walk.gpu,
        )
        .expect("replacement loaded");
        walk.scene.open_zone(next, &mut walk.content).expect("replacement installed");
        assert!(groups(&mut walk.scene) == 0 && !walk.scene.let_go(hold));
        walk.settle();
        assert_eq!(walk.drawing(), drawing);
        assert!(walk.content.streaming_parts().0.is_mounted(PACK));
        assert_eq!(walk.scene.stream_stats().expect("zone").failed, 0);
    }
    walk.scene.close_zone(&mut walk.content).expect("open").expect("closed");
    assert_eq!(walk.drawing(), 1, "only the character remains");
}

/// A pack mounted after the load's prewarm builds its own keys before a cell of it arrives, unless told not
/// to: a load's `--inventory-without` has to fail whichever pack lists the entry.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_builds_what_its_pack_lists_as_it_opens() {
    let key = PipelineKey {
        family: MaterialFamily::Environment,
        flags: MaterialFlags::empty(),
        format: PositionFormat::Float32,
        reflection: false,
    };
    let prewarmed = |keys: Vec<PipelineKey>, left_out: Option<String>| {
        let walk = Walk::listing(SMALL, small_settings(), Vec3::ZERO, keys, left_out);
        walk.renderer.stats().pipelines.prewarmed
    };
    // A renderer warms some of its own as it starts, whatever a pack lists.
    let listing_nothing = prewarmed(Vec::new(), None);
    assert!(prewarmed(vec![key], None) > listing_nothing, "the key was built");
    assert_eq!(prewarmed(vec![key], Some(format!("mesh {key}"))), listing_nothing, "the entry was left out");
}

#[test]
#[ignore = "needs a GPU"]
fn a_cell_reaches_the_packet_as_instance_deltas_and_lights_and_leaves_the_same_way() {
    // At a corner: its own cell and the two beside it and the one across are all within 32 m.
    let mut walk = Walk::new(SMALL, small_settings(), Vec3::new(16.0, 0.0, 16.0));
    let own = walk.drawing();
    let first = walk.settle();
    let stats = walk.scene.stream_stats().expect("a zone is open");
    assert_eq!(stats.failed, 0);
    let cells = stats.active - 1;
    assert!(cells >= 4, "{stats:?}");
    // The scene's own, the backdrop, and each cell's mesh and instances.
    assert_eq!(first.changed as u32, own as u32 + 1 + cells * (1 + SMALL.instances), "{stats:?}");
    assert_eq!(first.removed, 0);
    assert_eq!(first.unfading, 1, "the backdrop alone never fades near the eye");
    assert_eq!(first.lights as u32, cells * SMALL.lights);

    // Far enough off the zone's other corner that only cells there are left, and those first ones gone.
    walk.look_from(Vec3::new(112.0, 0.0, 112.0));
    let second = walk.settle();
    let after = walk.scene.stream_stats().expect("a zone is open");
    assert!(after.total_removed > 0);
    assert_eq!(second.removed as u32, cells * (1 + SMALL.instances));
    assert_eq!(walk.frame().changed, 0, "nothing moves once it's settled");
    assert_eq!(walk.frame().removed, 0);
}

#[test]
#[ignore = "needs a GPU"]
fn a_budget_of_one_shows_a_cell_a_thing_at_a_time_and_the_packet_agrees() {
    let budget = StreamBudget { entities: 1, micros: 0, grass_chunks: 8, pace: StreamPace::Clock };
    let settings = StreamSettings { budget, ..small_settings() };
    let mut walk = Walk::new(SMALL, settings, Vec3::new(16.0, 0.0, 16.0));
    // The load screen's frame places what it loaded, all at once: from there on, the budget.
    walk.frame();
    walk.look_from(Vec3::new(112.0, 0.0, 112.0));
    for _ in 0..2_000 {
        let frame = walk.frame();
        assert!(frame.changed <= 2, "{frame:?}");
        std::thread::sleep(Duration::from_micros(100));
    }
    let stats = walk.scene.stream_stats().expect("a zone is open");
    assert_eq!((stats.pending, stats.failed), (0, 0), "{stats:?}");
    assert!(stats.total_removed > 0);
}

/// A stage paced by steps, a counting walk's (M6 fix), opens its zone paced by steps: on a budget whose time is
/// spent before a frame starts, a frame still places up to the entities, where the clock's places one; and what a
/// frame's streaming asked for has landed by the next, so no place it asked for before is still loading, though
/// each read takes many frames' time to land ([`SlowReads`]): `Content::update` waits for them.
#[test]
#[ignore = "needs a GPU"]
fn a_stage_paced_by_steps_streams_its_zone_by_steps_and_lands_what_it_asked_for() {
    let budget = StreamBudget { entities: 4, micros: 0, grass_chunks: 8, pace: StreamPace::Clock };
    let settings = StreamSettings { budget, ..small_settings() };
    let most_placed = |pace| {
        let mut walk = Walk::paced(SMALL, settings, Vec3::new(16.0, 0.0, 16.0), pace);
        let paced = walk.scene.stream_settings().expect("a zone is open");
        assert_eq!(paced.budget, StreamBudget { pace, ..budget });
        // The load screen's frame places what it loaded, all at once: from there on, the budget.
        walk.frame();
        walk.look_from(Vec3::new(112.0, 0.0, 112.0));
        let mut most = 0;
        for _ in 0..2_000 {
            walk.frame();
            std::thread::sleep(Duration::from_millis(1));
            let stats = walk.scene.stream_stats().expect("a zone is open");
            most = most.max(stats.placed);
            if pace == StreamPace::Steps {
                assert_eq!(stats.loading, stats.asked, "only this frame's asks are on their way: {stats:?}");
            }
            if stats.pending == 0 {
                break;
            }
        }
        let stats = walk.scene.stream_stats().expect("a zone is open");
        assert_eq!((stats.pending, stats.failed), (0, 0), "{stats:?}");
        most
    };
    assert_eq!(most_placed(StreamPace::Clock), 1);
    assert_eq!(most_placed(StreamPace::Steps), 4);
}

#[test]
#[ignore = "needs a GPU"]
fn a_new_renderer_draws_what_the_zone_had_placed() {
    let mut walk = Walk::new(SMALL, small_settings(), Vec3::new(16.0, 0.0, 16.0));
    walk.settle();
    let cells = walk.scene.stream_stats().expect("a zone is open");

    let _old = walk.content.renderer_rebuilt();
    let mut renderer = Renderer::new(&walk.gpu, FORMAT, RenderSettings::default()).expect("renderer");
    walk.content.character(&mut renderer, &walk.gpu).expect("the character");
    walk.scene.set_zone_meshes(&mut walk.content, &mut renderer, &walk.gpu);
    walk.renderer = renderer;
    walk.scene.resend_instances();

    // Each entity draws the handle the new renderer has for its mesh, and frames go on over it.
    let zone = walk.scene.zone.as_mut().expect("a zone is open");
    let placed: Vec<(Entity, AssetId)> =
        zone.streamer.placed_mut().filter_map(|placed| placed.drawn()).collect();
    {
        let (_, meshes) = walk.content.streaming_parts();
        for (entity, mesh) in placed {
            let drawn = walk.scene.ecs.world().get::<RenderMesh>(entity).expect("it draws").0;
            assert_eq!(Some(drawn), meshes(mesh), "{mesh}");
        }
    }
    let frame = walk.frame();
    assert!(frame.changed as u32 > cells.active, "all of it, sent again: {frame:?}");
    assert_eq!(walk.scene.stream_stats().expect("a zone is open").failed, 0);
}

/// A zone ready to arrive in isn't on a new renderer until its look has come to it again: its sky and its water, which
/// nothing waits for as its meshes are finished there.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_coming_waits_for_its_look_on_a_new_renderer() {
    let settings = small_settings();
    let looks = [RoomLook::default(), RoomLook { sky: true, water: true, ..RoomLook::default() }];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.scene.prefetch_zone(room(1), settings);
    let until_ready = |walk: &mut Walk| {
        for _ in 0..100_000 {
            if walk.scene.zone_load(room(1).zone) == ZoneLoad::Ready {
                return;
            }
            walk.frame();
            std::thread::sleep(Duration::from_micros(100));
        }
        panic!("it never came: {:?}", walk.scene.zone_load(room(1).zone));
    };
    until_ready(&mut walk);

    let _old = walk.content.renderer_rebuilt();
    let mut renderer = Renderer::new(&walk.gpu, FORMAT, RenderSettings::default()).expect("renderer");
    walk.content.character(&mut renderer, &walk.gpu).expect("the character");
    walk.scene.set_zone_meshes(&mut walk.content, &mut renderer, &walk.gpu);
    walk.renderer = renderer;
    walk.scene.resend_instances();

    let early = walk.scene.arrive_in_zone(room(1).zone, &mut walk.content);
    assert!(early.is_none(), "arrived in with its look still to come to the renderer");
    until_ready(&mut walk);
    walk.scene.arrive_in_zone(room(1).zone, &mut walk.content).expect("it's ready");
    assert!(walk.content.zone_sky_material().is_some(), "its sky came first");
}

#[test]
#[ignore = "needs a GPU"]
fn closing_a_zone_takes_its_instances_away_and_lets_its_pack_go() {
    let mut walk = Walk::new(SMALL, small_settings(), Vec3::new(16.0, 0.0, 16.0));
    let own = walk.drawing();
    let opened = walk.settle();
    let live = opened.changed - own;

    // The character stays, in the pack the test put it in: so it can't go with the pack's assets.
    let report = walk.scene.close_zone(&mut walk.content).expect("a zone is open").expect("it unmounts");
    assert_eq!(report.cancelled, 0);
    assert!(report.unloaded > 0, "{report:?}");
    assert!(walk.scene.stream_stats().is_none());
    let frame = walk.frame();
    assert_eq!(frame.removed, live);
    assert_eq!(frame.lights, 0);
    let (server, _) = walk.content.streaming_parts();
    assert!(matches!(server.mount_state(PACK), MountState::Unmounted));
    assert!(!server.contains(SyntheticZone::id()));
    // Frames go on, with nothing left of it. And closing again is nothing to do.
    walk.frame();
    assert!(walk.scene.close_zone(&mut walk.content).is_none());
    // Its meshes, materials and textures came back: the character's, and the sky's, are what's left.
    walk.drain();
    let stats = walk.renderer.stats();
    assert_eq!(stats.meshes, 1, "{stats:?}");
    assert!(stats.meshes_freed > 0);
    assert_eq!(walk.content.texture_bytes(), 0);
}

/// Budgets of next to nothing, so that a server unloads whatever nothing holds as soon as nothing does.
fn nothing_cached() -> AssetBudgets {
    AssetBudgets { resident: [1; AssetKind::ALL.len()], ..AssetBudgets::UNLIMITED }
}

/// What a visit to one place holds on the renderer: the same on each visit, or something's leaking.
#[derive(Debug, PartialEq)]
struct Holds {
    draws: u32,
    instances: u32,
    meshes: u32,
    mesh_pool_bytes: u64,
    materials: u32,
    material_bytes: u64,
    texture_bytes: u64,
    gpu_textures: usize,
}

/// A walk out to the zone's far corner and back, over and over, with each cell evicted when it's left:
/// every return draws the same from the same room, and the buffers stop growing after the first.
#[test]
#[ignore = "needs a GPU"]
fn cells_evicted_and_entered_again_cost_nothing_more_each_time() {
    let zone = SyntheticZone { texture: 4, ..SMALL };
    let (home, away) = (Vec3::new(16.0, 0.0, 16.0), Vec3::new(112.0, 0.0, 112.0));
    let mut walk = Walk::with_budgets(zone, small_settings(), home, nothing_cached());
    let visit = |walk: &mut Walk, place: Vec3| {
        walk.look_from(place);
        walk.settle();
        walk.drain();
        let stats = walk.scene.stream_stats().expect("a zone is open");
        assert_eq!((stats.pending, stats.loading, stats.failed), (0, 0, 0), "{stats:?}");
        let stats = walk.renderer.stats();
        Holds {
            draws: stats.draws,
            instances: stats.instances,
            meshes: stats.meshes,
            mesh_pool_bytes: stats.mesh_pool_bytes,
            materials: stats.materials,
            material_bytes: stats.material_bytes,
            texture_bytes: walk.content.texture_bytes(),
            gpu_textures: walk.gpu_textures(),
        }
    };
    let at_home = visit(&mut walk, home);
    let at_away = visit(&mut walk, away);
    assert!(at_home.texture_bytes > 0, "{at_home:?}");
    let (capacity, growths) = {
        let stats = walk.renderer.stats();
        (stats.mesh_pool_capacity, stats.buffer_growths)
    };
    let mut freed = walk.renderer.stats().meshes_freed;
    assert!(freed > 0, "the first cells left");
    for lap in 0..6 {
        assert_eq!(visit(&mut walk, home), at_home, "lap {lap}");
        assert_eq!(visit(&mut walk, away), at_away, "lap {lap}");
        let stats = walk.renderer.stats();
        assert_eq!(stats.mesh_pool_capacity, capacity, "lap {lap}: the pool grew");
        assert_eq!(stats.buffer_growths, growths, "lap {lap}: a buffer grew");
        assert!(stats.meshes_freed > freed, "lap {lap}: the cells it left stayed");
        freed = stats.meshes_freed;
    }
}

/// The renderer set aside for a trial, and kept in the end, was told nothing of what the server unloaded
/// meanwhile: it gives those back all the same.
#[test]
#[ignore = "needs a GPU"]
fn a_renderer_kept_after_a_trial_gives_back_what_was_unloaded_during_it() {
    let zone = SyntheticZone { texture: 4, ..SMALL };
    let mut walk = Walk::new(zone, small_settings(), Vec3::new(16.0, 0.0, 16.0));
    walk.settle();
    walk.drain();
    let stats = walk.renderer.stats();
    assert!(stats.meshes > 1 && walk.content.texture_bytes() > 0, "{stats:?}");

    let old = walk.content.renderer_rebuilt();
    let mut trial = Renderer::new(&walk.gpu, FORMAT, RenderSettings::default()).expect("renderer");
    walk.scene.close_zone(&mut walk.content).expect("a zone is open").expect("it unmounts");
    walk.content.update(&mut trial, &walk.gpu);
    assert_eq!(trial.stats().meshes, 0, "the server's unloads went to the trial, which held none of it");

    // The trial fails. Back on the first renderer, what it holds of them goes.
    drop(trial);
    walk.content.keep_renderer(old);
    assert_eq!(walk.content.texture_bytes(), 0);
    walk.drain();
    let stats = walk.renderer.stats();
    assert_eq!(stats.meshes, 1, "only the character's: {stats:?}");
    assert!(stats.meshes_freed > 0, "{stats:?}");
}

/// A walk that takes in every cell of a zone bigger than its budgets, there and back, on each class of
/// device's settings and budgets: what's on the GPU stays in them, and a return costs no more room than
/// the way out. `--nocapture` in release reports it, with what uploads and the draw list's rebuilds
/// cost; a debug build, as CI's, walks a small zone on small budgets and holds the same.
#[test]
#[ignore = "needs a GPU"]
fn a_walk_over_a_whole_zone_keeps_what_it_holds_within_its_budgets() {
    let tiers = if cfg!(debug_assertions) {
        let zone = SyntheticZone { side: 8, quads: 4, texture: 8, ..SyntheticZone::LARGE };
        let settings =
            StreamSettings { activate: 64.0, load: 96.0, release: 128.0, ..StreamSettings::DESKTOP };
        let mut budgets = AssetBudgets::DESKTOP;
        budgets.resident[AssetKind::Mesh.index()] = 64 * 1024;
        budgets.resident[AssetKind::Texture.index()] = 16 * 1024;
        vec![("debug", zone, settings, budgets)]
    } else {
        let desktop = SyntheticZone { quads: 128, texture: 1024, ..SyntheticZone::LARGE };
        let mobile = SyntheticZone { quads: 64, texture: 512, ..SyntheticZone::LARGE };
        use sapphire_render::quality::{TierId, TierTable};
        let tiers = TierTable::shipped();
        let budgets = |id| Content::tier_budgets(tiers.get(id));
        vec![
            ("Desktop-Low", desktop, StreamSettings::DESKTOP, budgets(TierId::DesktopLow)),
            ("Mobile-Low", mobile, StreamSettings::MOBILE, budgets(TierId::MobileLow)),
        ]
    };
    for (name, zone, settings, budgets) in tiers {
        let width = zone.cell_size * zone.side as f32;
        // Up and down lanes close enough that every cell is loaded from one or another.
        let spacing = 2.0 * settings.load;
        let lanes = (width / spacing).ceil() as usize;
        let mut path = Vec::new();
        for lane in 0..lanes {
            let z = (lane as f32 + 0.5) * spacing;
            let (from, to) = if lane % 2 == 0 { (0.0, width) } else { (width, 0.0) };
            path.push(Vec3::new(from, 0.0, z));
            path.push(Vec3::new(to, 0.0, z));
        }
        let back: Vec<Vec3> = path.iter().rev().copied().collect();
        path.extend(back);
        // 40 m/s, at 60 frames a second.
        let step = 40.0 / 60.0;
        let (mesh_budget, texture_budget) =
            (budgets.resident(AssetKind::Mesh), budgets.resident(AssetKind::Texture));
        let mut walk = Walk::with_budgets(zone, settings, path[0], budgets);

        let mut frames = 0u32;
        let mut most_textures = 0;
        let mut most_mesh_bytes = 0;
        let mut most_resident_meshes = 0;
        let mut most_resident_textures = 0;
        let mut most_meshes = 0;
        let mut most_retiring = 0;
        let mut most_materials = 0;
        let mut half = None;
        let mut rebuilt = Vec::new();
        let mut steady = Vec::new();
        let mut grown = Vec::new();
        let mut plain = Vec::new();
        // The longest uploads, and the bytes they uploaded.
        let mut worst_uploads = (Duration::ZERO, 0);
        for (at, (&from, &to)) in path.iter().zip(&path[1..]).enumerate() {
            if at == path.len() / 2 {
                let stats = walk.renderer.stats();
                half = Some((stats.mesh_pool_capacity, stats.buffer_growths, stats.meshes_freed));
            }
            let steps = (from.distance(to) / step).ceil().max(1.0) as u32;
            for n in 0..steps {
                walk.look_from(from.lerp(to, n as f32 / steps as f32));
                let frame = walk.frame();
                frames += 1;
                let stats = walk.renderer.stats();
                most_textures = most_textures.max(walk.content.texture_bytes());
                most_mesh_bytes = most_mesh_bytes.max(stats.mesh_pool_bytes);
                let assets = walk.content.stats();
                let resident = assets.resident;
                if frames > 1 && frame.uploads > worst_uploads.0 {
                    worst_uploads = (frame.uploads, assets.last_upload.bytes);
                }
                most_resident_meshes = most_resident_meshes.max(resident[AssetKind::Mesh.index()]);
                most_resident_textures = most_resident_textures.max(resident[AssetKind::Texture.index()]);
                most_meshes = most_meshes.max(stats.meshes);
                most_retiring = most_retiring.max(stats.retiring);
                most_materials = most_materials.max(stats.materials);
                if frames > 1 {
                    (if frame.rebuilt { &mut rebuilt } else { &mut steady }).push(frame.prepare);
                    (if frame.grew { &mut grown } else { &mut plain }).push(frame.uploads);
                }
            }
        }
        let stats = walk.renderer.stats();
        let streaming = walk.scene.stream_stats().expect("a zone is open");
        assert_eq!(streaming.failed, 0, "{streaming:?}");
        let (capacity, growths, freed_out) = half.expect("it got halfway");
        assert!(freed_out > 0, "{name}: nothing was given back on the way out");
        assert!(stats.meshes_freed > freed_out, "{name}: nothing was given back on the way home");
        assert!(most_textures <= texture_budget, "{name}: {most_textures} of textures, of {texture_budget}");
        // The server counts loads on their way, and trims at its next update; the pool's bytes lag it by
        // what's on its way back through a frame. Either can pass a budget by that much, and no more.
        let near = |budget: u64| budget + budget / 8;
        assert!(
            most_resident_textures <= near(texture_budget),
            "{name}: {most_resident_textures}, of {texture_budget}"
        );
        assert!(
            most_resident_meshes <= near(mesh_budget),
            "{name}: {most_resident_meshes}, of {mesh_budget}"
        );
        assert!(
            most_mesh_bytes <= near(mesh_budget),
            "{name}: {most_mesh_bytes} of meshes, of {mesh_budget}"
        );
        assert_eq!(stats.mesh_pool_capacity, capacity, "{name}: the way back grew the pool");
        for list in [&mut rebuilt, &mut steady, &mut grown, &mut plain] {
            list.push(Duration::ZERO);
            list.sort_unstable();
        }
        let at =
            |list: &[Duration], percent: usize| list[(list.len() - 1) * percent / 100].as_secs_f64() * 1e6;
        println!(
            "{name} memory: {frames} frames over {} cells; textures most {:.0} MiB of {:.0}; meshes resident most \
             {:.0} MiB (textures {most_resident_textures}), in the pool most {:.0} MiB, of {:.0} (pool capacity {:.0} MiB, {} growths in all, {growths} on the way out); most meshes {most_meshes}, \
             materials {most_materials}, retiring {most_retiring}; freed {}; streaming over its budget in {} \
             frames, peak {:.0} us; the longest uploads were {:.1} MiB; prepare us with a rebuild ({}) p50 {:.0} \
             p99 {:.0} worst {:.0}, without ({}) p50 {:.0} p99 {:.0} worst {:.0}; uploads us with growth ({}) p50 \
             {:.0} worst {:.0}, without ({}) p50 {:.0} p99 {:.0} worst {:.0}",
            zone.side * zone.side,
            most_textures as f64 / 1048576.0,
            texture_budget as f64 / 1048576.0,
            most_resident_meshes as f64 / 1048576.0,
            most_mesh_bytes as f64 / 1048576.0,
            mesh_budget as f64 / 1048576.0,
            stats.mesh_pool_capacity as f64 / 1048576.0,
            stats.buffer_growths,
            stats.meshes_freed,
            streaming.over_budget_frames,
            streaming.peak_time.as_secs_f64() * 1e6,
            worst_uploads.1 as f64 / 1048576.0,
            rebuilt.len() - 1,
            at(&rebuilt, 50),
            at(&rebuilt, 99),
            at(&rebuilt, 100),
            steady.len() - 1,
            at(&steady, 50),
            at(&steady, 99),
            at(&steady, 100),
            grown.len() - 1,
            at(&grown, 50),
            at(&grown, 100),
            plain.len() - 1,
            at(&plain, 50),
            at(&plain, 99),
            at(&plain, 100),
        );
    }
}

/// A sprint across a zone, on each class of device's settings: what §3.2's row reads, with what the
/// uploads cost beside it. `--nocapture` in release gives figures to hold against 500 and 1,000 µs; a
/// debug build, as CI's, walks a small zone and only holds that nothing fails.
#[test]
#[ignore = "needs a GPU"]
fn a_walk_across_a_zone_stays_on_its_budget() {
    for (name, settings) in [("Desktop-Low", StreamSettings::DESKTOP), ("Mobile-Low", StreamSettings::MOBILE)]
    {
        let zone = if cfg!(debug_assertions) {
            SyntheticZone { side: 8, quads: 4, ..SyntheticZone::LARGE }
        } else {
            SyntheticZone::LARGE
        };
        let width = zone.cell_size * zone.side as f32;
        let middle = width / 2.0;
        let mut walk = Walk::new(zone, settings, Vec3::new(0.0, 0.0, middle));
        // 10 m/s, at 60 frames a second.
        let step = 10.0 / 60.0;
        let frames = (width / step) as usize;
        let mut times = Vec::with_capacity(frames);
        let mut uploads = Vec::with_capacity(frames);
        let mut first = Duration::ZERO;
        let mut over = 0;
        let mut most_placed = 0;
        let mut most_entities = 0;
        for frame in 0..frames {
            walk.look_from(Vec3::new(frame as f32 * step, 0.0, middle));
            let drawn = walk.frame();
            uploads.push(drawn.uploads);
            let stats = walk.scene.stream_stats().expect("a zone is open");
            most_placed = most_placed.max(if frame == 0 { 0 } else { stats.placed });
            most_entities = most_entities.max(stats.entities);
            // The first frame places a load screen's worth, off the budget.
            if frame == 0 {
                first = stats.time;
                continue;
            }
            over += u32::from(stats.time.as_micros() > u128::from(settings.budget.micros));
            times.push(stats.time);
            assert!(stats.placed <= settings.budget.entities, "{stats:?}");
        }
        let stats = walk.scene.stream_stats().expect("a zone is open");
        assert_eq!(stats.failed, 0, "{stats:?}");
        assert!(stats.total_removed > 0, "it left some behind: {stats:?}");
        times.sort_unstable();
        uploads.sort_unstable();
        let at =
            |list: &[Duration], percent: usize| list[(list.len() - 1) * percent / 100].as_secs_f64() * 1e6;
        println!(
            "{name} walk: {frames} frames, {} cells; first frame us {:.1}; after it streaming us p50 {:.1} p99 \
             {:.1} p99.9 {:.1} worst {:.1} against {}, {over} over; uploads us p50 {:.1} p99 {:.1} worst {:.1}; \
             most placed in a frame {most_placed}, most entities {most_entities}, placed {} removed {}",
            zone.side * zone.side,
            first.as_secs_f64() * 1e6,
            at(&times, 50),
            at(&times, 99),
            times[(times.len() - 1) * 999 / 1000].as_secs_f64() * 1e6,
            at(&times, 100),
            settings.budget.micros,
            at(&uploads, 50),
            at(&uploads, 99),
            at(&uploads, 100),
            stats.total_placed,
            stats.total_removed,
        );
    }
}

fn no_limits() -> AssetBudgets {
    AssetBudgets::UNLIMITED
}

/// A zone coming next costs a hub no change on screen: nothing's placed until it's arrived in, and its pack
/// comes with `mount`, its meshes and its pipelines over frames. Arriving takes the last zone's all away.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_coming_next_places_nothing_until_it_is_arrived_in_and_then_the_last_one_goes() {
    let settings = small_settings();
    let key = PipelineKey {
        family: MaterialFamily::Environment,
        flags: MaterialFlags::empty(),
        format: PositionFormat::Float32,
        reflection: false,
    };
    let mut walk = Walk::rooms(SMALL, 2, no_limits(), vec![key]);
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    let at_first = walk.holds();
    let drawing = walk.drawing();

    // What the hub says is next: nobody's going yet.
    walk.scene.prefetch_exits(&mut walk.content, settings);
    let target = room(1);
    assert_eq!(
        walk.scene.zone_exit(exit_to(1), &mut walk.content),
        Some(target.clone()),
        "it reads what the zone says",
    );
    assert_eq!(walk.scene.zone_load(target.zone), ZoneLoad::Waiting);
    let mut frames = 0;
    while walk.scene.zone_load(target.zone) != ZoneLoad::Ready {
        let frame = walk.frame();
        assert_eq!((frame.changed, frame.removed), (0, 0), "nothing on stage moved: {frame:?}");
        frames += 1;
        assert!(frames < 100_000, "it never came");
        std::thread::sleep(Duration::from_micros(100));
    }
    assert_eq!(walk.drawing(), drawing, "and nothing's placed");
    let coming = walk.holds();
    assert!(coming.resident > at_first.resident, "{coming:?} over {at_first:?}");
    let (server, _) = walk.content.streaming_parts();
    assert!(matches!(server.mount_state(&room_pack(0)), MountState::Mounted));
    assert!(matches!(server.mount_state(&room_pack(1)), MountState::Mounted));

    // A trip takes what's already there. The room it arrives in leads back, so the last one's pack stays
    // mounted for it (M5 M6), though nobody's asked for the last zone again yet.
    let stopwatch = Stopwatch::start();
    walk.trip(1, settings);
    assert!(stopwatch.elapsed() < Duration::from_secs(5));
    let (server, _) = walk.content.streaming_parts();
    assert!(matches!(server.mount_state(&room_pack(0)), MountState::Mounted));
    assert!(walk.scene.zone_load(room(0).zone) == ZoneLoad::Waiting, "and nobody's asked for the last");
    // Once it's all in, as the first room was counted.
    walk.holds();
    assert_eq!(walk.drawing(), drawing);
}

/// A trip into a zone whose `surfaces` name a kind for a terrain layer takes the layers its footsteps read ready
/// (M6 W13c): built on a job as the zone came, before it's ready to arrive in, so the swap builds none; a hub's next
/// zone builds its own under the prefetch, before anyone goes (a warm trip's); the stage counts what it holds, the
/// zone on stage's and those coming; and a zone coming that nobody goes to, dropped when another arrives, drops its
/// layers with it. A zone naming none builds none.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_takes_the_ground_layers_its_zone_built_as_it_came() {
    let settings = small_settings();
    let looks = [
        RoomLook::default(),
        RoomLook { terrain: true, ..RoomLook::default() },
        RoomLook { terrain: true, ..RoomLook::default() },
        RoomLook::default(),
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(8.0, 0.5, 8.0));
    walk.trip(0, settings);
    assert!(walk.scene.ground_layers().is_none(), "room 0 names no layer's kind");
    // A bad post-trip walk must fail before selecting its rail or laying any prints on the new ground.
    let error = walk.scene.walk_zone("rail", -1.0, &walk.content).unwrap_err();
    assert!(error.contains("walk speed"), "{error}");
    assert_eq!(walk.scene.zone_walked(), None);
    assert_eq!(walk.scene.ground_layer_bytes(), 0);

    // Room 1 comes as the hub's next: its layers are built before it's ready, with nobody going.
    let ready = |walk: &mut Walk, to: u32| {
        walk.scene.prefetch_exits(&mut walk.content, settings);
        let mut frames = 0;
        while walk.scene.zone_load(room(to).zone) != ZoneLoad::Ready {
            walk.frame();
            frames += 1;
            assert!(frames < 100_000, "room {to} never came");
            std::thread::sleep(Duration::from_micros(100));
        }
        walk.scene.zone_built_ground(room(to).zone).expect("built before it's ready to arrive in")
    };
    let first = ready(&mut walk, 1);
    assert_eq!(first.layer_at(4.0, 4.0), Some(0), "the −X half's meadow");
    assert_eq!(first.layer_at(28.0, 4.0), Some(1), "the +X half's rock");
    assert_eq!(walk.scene.ground_layer_bytes(), first.bytes(), "counted while it comes");
    assert!(walk.scene.ground_layers().is_none());

    // The trip only takes them: the very layers built as it came.
    walk.trip(1, settings);
    let taken = walk.scene.ground_layers().expect("room 1's");
    assert!(Arc::ptr_eq(&taken, &first));
    assert_eq!(walk.scene.ground_layer_bytes(), first.bytes());

    // Room 2, the next hub's, builds its own under the prefetch: a warm trip's.
    let second = ready(&mut walk, 2);
    assert!(!Arc::ptr_eq(&second, &first));
    assert_eq!(
        walk.scene.ground_layer_bytes(),
        first.bytes() + second.bytes(),
        "the zone on stage's and the next's"
    );

    // Nobody goes to room 2: the trip goes to room 3 instead, whose exit leads elsewhere, and room 2's layers go
    // with it, as do room 1's, left behind.
    drop((taken, first));
    walk.trip(3, settings);
    assert!(walk.scene.ground_layers().is_none(), "room 3 names no layer's kind");
    assert_eq!(walk.scene.ground_layer_bytes(), 0);
    assert_eq!(Arc::strong_count(&second), 1, "room 2's layers went with it");
}

/// A trip brings the water of the zone it arrives in (M6 W3b): the coming zone's bodies are on the renderer
/// unshown before it arrives, the arrival shows them, and the last zone's are freed with it; and the water twin
/// samples the arrived zone's bodies alone (M6 H1a).
#[test]
#[ignore = "needs a GPU"]
fn a_trip_brings_the_water_of_the_zone_it_arrives_in() {
    let settings = small_settings();
    let looks = [
        RoomLook { water: true, ..RoomLook::default() },
        RoomLook::default(),
        RoomLook { water: true, ..RoomLook::default() },
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(8.0, 0.5, 8.0));
    for (to, shown) in [(0, 1), (1, 0), (2, 1), (0, 1)] {
        walk.trip(to, settings);
        // What the last zone let go of gone, and the next one coming, its water with it.
        walk.holds();
        walk.scene.prefetch_exits(&mut walk.content, settings);
        let next = (to + 1) % 3;
        let mut frames = 0;
        while looks[next as usize].water
            && !walk.content.water_on_renderer().contains(&RoomLook::water_id(next))
        {
            walk.frame();
            frames += 1;
            assert!(frames < 10_000, "room {next}'s pond never came");
            std::thread::sleep(Duration::from_micros(100));
        }
        walk.frame();
        let on_renderer = walk.content.water_on_renderer();
        let stats = walk.renderer.stats().water;
        assert_eq!(stats.shown, shown, "in room {to}, its own pond alone draws");
        assert_eq!(on_renderer.contains(&RoomLook::water_id(to)), looks[to as usize].water, "in room {to}");
        let left = (to + 2) % 3;
        assert!(
            !on_renderer.contains(&RoomLook::water_id(left)),
            "in room {to}, room {left}'s pond is freed"
        );
        assert_eq!(stats.bodies as usize, on_renderer.len(), "in room {to}");
        // The water twin samples the arrived room's pond alone (M6 H1a): the coming room's isn't its yet.
        let bodies = walk.scene.water_twin().bodies().len();
        assert_eq!(bodies, usize::from(looks[to as usize].water), "in room {to}, the twin's bodies");
    }
}

/// Two full wet zones and a second exit may overlap. Only the current zone draws, including after
/// a return trip that finds the outgoing room already resident.
#[test]
#[ignore = "needs a GPU"]
fn water_draw_slots_are_per_zone_during_a_trip() {
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &[], no_limits());
    for (room, count) in [(0, 16), (1, 16), (2, 9), (3, 8)] {
        let mut assets = Vec::new();
        let mut ponds = Vec::new();
        for index in 0..count {
            let (mut volume, mut mesh) = pond(index % 2 == 0);
            volume.name = format!("pond_{index}");
            volume.id = sapphire_core::Name::new(&volume.name).as_u64();
            mesh.body = volume.id;
            let id = SyntheticZone::room_id(room).sub_asset(&volume.name);
            let bytes = mesh.to_cooked().expect("a water mesh");
            assets.push(
                PackAsset::encode(id, AssetKind::WaterMesh, Codec::Lz4, &bytes, Vec::new(), 3).unwrap(),
            );
            ponds.push((volume, id));
        }
        ponds.sort_by_key(|(volume, _)| volume.id);
        let mut exits = [room ^ 1, room ^ 2].map(|next| CookedExit {
            id: exit_to(next),
            name: format!("to_room_{next}"),
            to: SyntheticZone::room_id(next),
            pack: room_pack(next),
            arrive: 0,
            prefetch: true,
        });
        exits.sort_unstable_by_key(|exit| exit.id);
        let bytes = SMALL
            .dressed_zone_pack(room, exits.to_vec(), assets, |zone| {
                for (volume, id) in ponds {
                    zone.presentation.water.push(sapphire_zone::CookedWaterSurface {
                        id: volume.id,
                        material: None,
                        probe: None,
                        shore_margin: 0.5,
                        mesh: Some(id),
                        river: None,
                    });
                    zone.simulation.water.push(volume);
                }
            })
            .expect("a pack");
        source.insert(&room_pack(room), bytes);
    }
    walk.look_from(Vec3::new(8.0, 0.5, 8.0));
    let settings = small_settings();
    for (to, shown) in [(0, 16), (1, 16), (0, 16), (2, 9), (3, 8)] {
        walk.trip(to, settings);
        walk.scene.prefetch_exits(&mut walk.content, settings);
        for next in [to ^ 1, to ^ 2] {
            for _ in 0..10_000 {
                if walk.scene.zone_load(room(next).zone) != ZoneLoad::Waiting {
                    break;
                }
                walk.frame();
                std::thread::sleep(Duration::from_micros(100));
            }
            assert_eq!(walk.scene.zone_load(room(next).zone), ZoneLoad::Ready);
        }
        walk.frame();
        let stats = walk.renderer.stats().water;
        assert_eq!(stats.shown, shown);
        assert!(stats.bodies > 16);
        assert_eq!(walk.scene.water_twin().bodies().len(), shown as usize);
    }
}

/// A frozen pond draws as ice (M6 V6): each room's inventory declares ice where its pond is frozen and water where
/// it's liquid, and neither without one; in a room whose pond is frozen the renderer draws it through the ice
/// pipeline and never as water, and a room with a liquid pond draws no ice. The first trip, into the frozen room
/// from none with water, builds no water pipeline and nothing on first use: the coming pond, uploaded unshown
/// before its look says it's frozen, builds nothing.
#[test]
#[ignore = "needs a GPU"]
fn a_frozen_pond_draws_as_ice() {
    let settings = small_settings();
    let looks = [
        RoomLook { water: true, ..RoomLook::default() },
        RoomLook { water: true, frozen: true, ..RoomLook::default() },
        RoomLook::default(),
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    for (room, look) in looks.iter().enumerate() {
        let inventory = walk.content.zone_pipelines(&format!("room_{room}")).expect("the room's inventory");
        let declared = (inventory.water, inventory.ice);
        assert_eq!(declared, (look.water && !look.frozen, look.water && look.frozen), "room {room}");
    }
    walk.look_from(Vec3::new(8.0, 0.5, 8.0));
    for to in [1, 2, 0] {
        let first_uses = walk.renderer.stats().pipelines.first_use_builds;
        walk.trip(to, settings);
        walk.holds();
        walk.frame();
        let stats = walk.renderer.stats();
        if to == 1 {
            let built = stats.pipelines.first_use_builds - first_uses;
            assert_eq!(
                (stats.water.pipelines, built),
                (0, 0),
                "into the frozen room, no water and no first use"
            );
        }
        let (water, ice) = (stats.water, stats.ice_surfaces);
        let frozen = looks[to as usize].frozen;
        assert_eq!(water.shown, u32::from(looks[to as usize].water), "in room {to}, its own pond shown");
        assert_eq!(ice.frames > 0, frozen, "in room {to}, ice where its pond is frozen alone");
        if frozen {
            assert_eq!((ice.draws, water.draws, ice.pipelines), (1, 0, 1), "in room {to}, the pond as ice");
        }
    }
}

/// A layout of a zone whole (M6 W14c, the editor's zone view) stands its terrain and its plants as a zone's load does,
/// takes whole tiles onto that terrain (the editor's documents), and lets both go at the next layout: a pack with no
/// zone leaves no terrain on the renderer and no plants in the field.
#[test]
#[ignore = "needs a GPU"]
fn a_whole_layout_stands_its_terrain_and_plants_takes_tiles_and_lets_them_go() {
    let looks = [RoomLook { terrain: true, foliage: true, ..RoomLook::default() }];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    let Walk { scene, content, renderer, gpu, .. } = &mut walk;
    scene.lay_out_whole_zone(content, &room_pack(0), &[], renderer, gpu).expect("laid out");
    assert!(walk.renderer.has_terrain(), "the room's terrain is on the renderer at once");
    walk.frame();
    walk.frame();
    let field = walk.renderer.stats().foliage_field;
    assert!(field.kinds > 0 && field.plants > 0, "the room's plants are in the field: {field:?}");
    let side = walk.renderer.terrain_tile([0, 0]).expect("the room's cell").heights.len().isqrt() as u32;
    let raised = TileFile::filled(side, Control::default(), [255; 4], 40_000, [0, 0]).to_bytes();
    walk.content.lay_layout_terrain(&[([0, 0], &raised[..])], &mut walk.renderer).expect("laid");
    let drawn = walk.renderer.terrain_tile([0, 0]).expect("the room's cell");
    assert!(drawn.heights.iter().all(|&height| height == 40_000), "the tile's heights are drawn");
    // A later tile of the same cell is laid over the first.
    let lower = TileFile::filled(side, Control::default(), [255; 4], 20_000, [0, 0]).to_bytes();
    walk.content.lay_layout_terrain(&[([0, 0], &lower[..])], &mut walk.renderer).expect("laid again");
    let drawn = walk.renderer.terrain_tile([0, 0]).expect("the room's cell");
    assert!(drawn.heights.iter().all(|&height| height == 20_000), "the later tile is drawn");
    let other = TileFile::filled(side + 1, Control::default(), [255; 4], 0, [0, 0]).to_bytes();
    let refused = walk.content.lay_layout_terrain(&[([0, 0], &other[..])], &mut walk.renderer);
    assert!(refused.expect_err("another side").contains("samples a side"));
    let lacked = walk.content.lay_layout_terrain(&[([5, 5], &raised[..])], &mut walk.renderer);
    assert!(lacked.expect_err("no such cell").contains("isn't its terrain's"));

    let Walk { scene, content, renderer, gpu, .. } = &mut walk;
    scene.lay_out_whole_zone(content, BASE_PACK, &[], renderer, gpu).expect("a pack with no zone mounts");
    walk.frame();
    assert!(!walk.renderer.has_terrain(), "the last layout's terrain is let go");
    assert_eq!(walk.renderer.stats().foliage_field.kinds, 0, "and its plants");
    let left = walk.content.lay_layout_terrain(&[([0, 0], &raised[..])], &mut walk.renderer);
    assert!(left.expect_err("no terrain").contains("no layout's terrain"));
}

/// A whole layout places what a zone's load places (M6 W14c's review, the bridge between the editor's zone pane and a
/// game's zone): the same room, standing on its terrain with its plants, laid out whole on one stage and loaded
/// through a streamer that reaches every cell on another, gives the renderer the same terrain, tile for tile, and the
/// field the same kinds and plants, and both draw them from the same camera. The frames still differ by the zone's
/// look, which a load takes and a layout doesn't (its light and ambient: every pixel, by up to about 155 codes, with
/// the hour held, the plain sky, no fog and the eye settled), so a capture of a game's zone isn't the pane's frame:
/// the pane is checked against a capture of a layout (the editor's `viewport_stage`).
#[test]
#[ignore = "needs a GPU"]
fn a_whole_layout_places_what_a_zones_load_places() {
    let looks = [RoomLook { terrain: true, foliage: true, ..RoomLook::default() }];
    let place = Vec3::new(16.0, 0.0, 16.0);
    // The streamer reaches every cell, as a layout places them all.
    let settings = StreamSettings { activate: 512.0, load: 600.0, release: 700.0, ..small_settings() };
    let mut loaded = Walk::dressed_rooms(SMALL, &looks, no_limits());
    loaded.trip(0, settings);
    loaded.settle();
    loaded.look_from(place);
    let mut laid = Walk::dressed_rooms(SMALL, &looks, no_limits());
    let Walk { scene, content, renderer, gpu, .. } = &mut laid;
    scene.lay_out_whole_zone(content, &room_pack(0), &[], renderer, gpu).expect("laid out");
    laid.look_from(place);
    for walk in [&mut loaded, &mut laid] {
        walk.scene.set_day(12.0, None);
        walk.scene.set_plain_sky(true);
        walk.scene.set_fog(false);
        for _ in 0..16 {
            walk.renderer.settle_eye();
            walk.frame();
        }
        walk.renderer.settle_eye();
    }
    let field = (loaded.renderer.stats().foliage_field, laid.renderer.stats().foliage_field);
    assert_eq!(
        (field.0.kinds, field.0.plants),
        (field.1.kinds, field.1.plants),
        "the same plants: {field:?}"
    );
    assert!(field.0.chunks_drawn > 0 && field.1.chunks_drawn > 0, "both draw plants: {field:?}");
    let shape = loaded.renderer.terrain_shape().expect("the load's terrain");
    assert_eq!(Some(shape), laid.renderer.terrain_shape(), "the same terrain");
    for z in 0..shape.cells[1] as i32 {
        for x in 0..shape.cells[0] as i32 {
            let cell = [shape.first[0] + x, shape.first[1] + z];
            assert_eq!(loaded.renderer.terrain_tile(cell), laid.renderer.terrain_tile(cell), "cell {cell:?}");
        }
    }
    let (a, b) = (loaded.pixels(), laid.pixels());
    let differ = a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b).count();
    let most = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    println!(
        "a whole layout against a zone's load: {differ} of {} pixels differ, by at most {most}",
        a.len() / 4
    );
}

#[test]
#[ignore = "needs a GPU"]
fn a_layout_releases_its_mesh_with_the_last_placement() {
    let mut walk = Walk::rooms(SMALL, 2, no_limits(), vec![]);
    let Walk { scene, content, renderer, gpu, .. } = &mut walk;
    let item = LaidOut { mesh: SyntheticZone::room_instance_mesh(0), transform: Mat4::IDENTITY };
    let pack = room_pack(0);
    let layout = scene.lay_out_zone(content, &pack, &[item; 2], renderer, gpu).unwrap();
    assert!(layout.missing.is_empty());
    scene.lay_out_zone(content, &pack, &[item], renderer, gpu).unwrap();
    assert!(!content.streaming_parts().0.unload(item.mesh));
    assert!(scene.lay_out_zone(content, "absent", &[], renderer, gpu).is_err());
    let layout = scene.lay_out_zone(content, &pack, &[item], renderer, gpu).unwrap();
    assert_eq!(layout.spawned, 0, "the failed mount left the placement in place");
    scene.lay_out_zone(content, &pack, &[], renderer, gpu).unwrap();
    assert!(content.streaming_parts().0.unload(item.mesh));
}

#[test]
#[ignore = "needs a GPU"]
fn a_failed_layout_keeps_the_previous_world_until_the_editor_leaves_it() {
    let looks = [RoomLook { water: true, ..RoomLook::default() }];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    let Walk { scene, content, renderer, gpu, .. } = &mut walk;
    let item = LaidOut { mesh: SyntheticZone::room_instance_mesh(0), transform: Mat4::IDENTITY };
    let layout = scene.lay_out_whole_zone(content, &room_pack(0), &[item], renderer, gpu).unwrap();
    assert!(layout.missing.is_empty());
    assert!(scene.lay_out_whole_zone(content, "absent", &[], renderer, gpu).is_err());
    walk.frame();
    assert_eq!(walk.renderer.stats().water.shown, 1);
    assert_eq!(walk.scene.water_twin().bodies().len(), 1);
    assert!(!walk.content.streaming_parts().0.unload(item.mesh));
    walk.scene.close_whole_layout(&mut walk.content);
    assert!(walk.content.water_bodies().is_empty());
    assert!(walk.content.streaming_parts().0.unload(item.mesh));
    walk.frame();
    assert_eq!(walk.renderer.stats().water.shown, 0);
    assert!(walk.scene.water_twin().bodies().is_empty());
}

#[test]
#[ignore = "needs a GPU"]
fn a_failed_terrain_tile_leaves_the_current_grid_and_water_in_place() {
    let looks = [
        RoomLook { water: true, grid: Some(vec![6.0]), ..RoomLook::default() },
        RoomLook {
            water: true,
            frozen: true,
            grid: Some(vec![9.0]),
            terrain: true,
            bad_tile: true,
            ..RoomLook::default()
        },
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    let Walk { content, renderer, gpu, .. } = &mut walk;
    let _first = content.begin_zone(room(0).zone, &room_pack(0), renderer, gpu).unwrap();
    assert_eq!(content.probe_hours(), [6.0]);
    assert!(content.begin_zone(room(1).zone, &room_pack(1), renderer, gpu).is_err());
    assert_eq!(content.probe_hours(), [6.0]);
    assert!(!content.water_bodies()[0].frozen);
    walk.frame();
    assert_eq!(walk.content.probe_hours(), [6.0]);
    assert!(!walk.content.water_bodies()[0].frozen);
}

#[test]
#[ignore = "needs a GPU"]
fn a_layout_that_fails_partway_never_publishes_its_water() {
    let looks = [RoomLook { water: true, lost_material: true, ..RoomLook::default() }];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    let Walk { scene, content, renderer, gpu, .. } = &mut walk;
    let failed = scene.lay_out_whole_zone(content, &room_pack(0), &[], renderer, gpu);
    assert!(failed.is_err(), "the pond's material is in no pack");
    assert!(content.water_bodies().is_empty(), "the failed mount never took the pond's twin");
    scene.lay_out_whole_zone(content, BASE_PACK, &[], renderer, gpu).expect("a pack with no zone mounts");
    assert!(content.water_bodies().is_empty(), "the failed layout's pond is let go");
    walk.frame();
    assert!(walk.content.water_on_renderer().is_empty());
    let water = walk.renderer.stats().water;
    assert_eq!((water.shown, water.bodies), (0, 0), "no water is on the stage: {water:?}");
}

/// A camera going under a pond's surface (M6 W4): the packet holds the pond's surface over the eye and its look
/// while the eye is under it or within reach over it, as the twin answers there, and none above; the renderer draws
/// the water's fog on those frames alone, its underside too from below, and the sun's caustics with the picture's
/// wobble (M6 H4: a bend on the desktops, the camera's sway on the phones); and going in and out builds no pipeline.
#[test]
#[ignore = "needs a GPU"]
fn a_camera_going_under_a_ponds_surface_draws_the_water_and_builds_nothing() {
    let settings = small_settings();
    let looks = [RoomLook { water: true, ..RoomLook::default() }, RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    // Desktop-Low's renderer, which dives (M6 H4).
    let tiers = TierTable::shipped();
    let tier = tiers.tiers().iter().find(|tier| tier.id == TierId::DesktopLow).expect("a tier");
    let _old = walk.content.renderer_rebuilt();
    let mut renderer = Renderer::new(&walk.gpu, FORMAT, tier.render_settings()).expect("renderer");
    walk.content.character(&mut renderer, &walk.gpu).expect("the character");
    walk.renderer = renderer;
    walk.scene.resend_instances();
    walk.scene.set_world_tier(tier.id);
    walk.scene.set_day(12.0, None);
    walk.look_from(Vec3::new(8.0, 2.0, 8.0));
    walk.trip(0, settings);
    walk.holds();
    walk.frame();
    walk.frame();
    let first_uses = walk.renderer.stats().pipelines.first_use_builds;
    let stand = walk.scene.zone.as_ref().expect("a zone").stand;
    // The pond is 8 m across at the room's corner, its surface half a metre up (`pond`).
    for (y, under) in [(2.5, false), (0.54, true), (0.3, true), (0.05, true), (0.54, true), (3.0, false)] {
        let eye = Vec3::new(8.0, y, 8.0) - stand;
        walk.scene.camera_mut().set_view(eye, Vec3::new(1.0, 0.0, 0.2), 0.75);
        let mut seen = None;
        walk.frame_seeing(|packet| seen = Some(packet.clone()));
        let packet = seen.expect("a packet");
        let camera = packet.main_view().expect("a view").camera;
        assert!(camera.position.abs_diff_eq(eye, 1e-4), "at {y}: {:?}", camera.position);
        let seconds = shader_time(packet.time_seconds);
        let twin = walk.scene.water_twin().under(camera.position + stand, seconds, walk.scene.water_floor());
        assert_eq!(twin.is_some(), under, "at {y}");
        let wanted = twin.map(|twin| Underwater {
            surface_y: twin.surface_y - stand.y,
            tint: twin.look.tint,
            density: twin.look.density,
            frozen: twin.frozen,
        });
        assert_eq!(packet.underwater, wanted, "at {y}");
        if let Some(water) = packet.underwater {
            assert_eq!(water.surface_y + stand.y, 0.5, "a still pond's surface");
            assert_eq!(water.tint, crate::water::UnderLook::default().tint, "the renderer's own water");
        }
        // The picture bends under the surface alone, more the deeper (M6 H4).
        let bends: Vec<f32> = packet.vfx.distortions.iter().map(|bend| bend.strength).collect();
        assert_eq!(bends.len(), usize::from(y < 0.5), "at {y}: {bends:?}");
        assert!(bends.iter().all(|&strength| strength > 0.0 && strength < 0.005), "at {y}: {bends:?}");
        let stats = walk.renderer.stats();
        assert_eq!(stats.water.dive_passes, u32::from(under), "at {y}: the sun's caustics");
        assert_eq!(stats.fog.underwater, under, "at {y}: the water's fog");
        assert_eq!(stats.water.underside_draws, u32::from(y <= 0.5), "at {y}: the underside from below");
    }
    let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
    assert_eq!(built, 0, "in and out of the water, building nothing");

    // The phones sway the drawn camera instead, and bend nothing; with the caustics off nothing wobbles (M6 H4).
    let eye = Vec3::new(8.0, 0.05, 8.0) - stand;
    let drawn = |walk: &mut Walk| {
        walk.scene.camera_mut().set_view(eye, Vec3::new(1.0, 0.0, 0.2), 0.75);
        let still = walk.scene.camera_mut().camera_data(1.0);
        let mut seen = None;
        walk.frame_seeing(|packet| seen = Some(packet.clone()));
        let packet = seen.expect("a packet");
        assert!(packet.underwater.is_some());
        let camera = packet.main_view().expect("a view").camera;
        (camera.view != still.view, camera.proj != still.proj, packet.vfx.distortions.len())
    };
    walk.scene.set_world_tier(TierId::MobileHigh);
    let swayed = [drawn(&mut walk), drawn(&mut walk)];
    assert!(swayed.iter().any(|&(rolls, ..)| rolls), "{swayed:?}");
    assert!(swayed.iter().all(|&(_, zooms, _)| !zooms), "the field of view sizes the cascades: {swayed:?}");
    assert!(swayed.iter().all(|&(.., bends)| bends == 0), "{swayed:?}");
    walk.scene.set_caustics(false);
    assert_eq!(drawn(&mut walk), (false, false, 0), "off on a phone");
    walk.scene.set_world_tier(TierId::DesktopLow);
    assert_eq!(drawn(&mut walk), (false, false, 0), "off on a desktop");
}

/// A camera at a fall and under ice (after M6 Z3's review), at exact points rather than a sandbox's run: behind the
/// fall's curtain, over the pool's reach, it's in no water, so no fog and no dive; in the fall's sheet it's in the
/// river at the sheet's surface, and in the pool under the fall at the foot's, each with the water's fog and, by day on
/// Desktop-Low, the dive's caustics. Under a frozen pond it's in the pond's water, its fog drawn, but no sun's caustics
/// reach through the ice: no dive pass and no wobble.
#[test]
#[ignore = "needs a GPU"]
fn a_camera_at_a_fall_and_under_ice_dives_where_the_water_holds_it_and_the_sun_reaches() {
    let settings = small_settings();
    let looks = [
        RoomLook { water: true, falls: true, ..RoomLook::default() },
        RoomLook { water: true, frozen: true, ..RoomLook::default() },
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    // Desktop-Low's renderer, which dives (M6 H4).
    let tiers = TierTable::shipped();
    let tier = tiers.tiers().iter().find(|tier| tier.id == TierId::DesktopLow).expect("a tier");
    let _old = walk.content.renderer_rebuilt();
    let mut renderer = Renderer::new(&walk.gpu, FORMAT, tier.render_settings()).expect("renderer");
    walk.content.character(&mut renderer, &walk.gpu).expect("the character");
    walk.renderer = renderer;
    walk.scene.resend_instances();
    walk.scene.set_world_tier(tier.id);
    walk.scene.set_day(12.0, None);
    walk.look_from(Vec3::new(28.5, 2.0, 8.0));
    // Near the lip the river's surface is at 4.5 m and the sheet reaches 2.04 m under it; halfway down the fall
    // its surface is at 2.5 m, the sheet's under it to 0.46 m; the foot is at 0 m (the twin's own test's).
    let fall = [
        (Vec3::new(28.1, 1.5, 8.0), None),
        (Vec3::new(28.5, 1.5, 8.0), Some(2.5)),
        (Vec3::new(28.5, -1.0, 8.0), Some(0.0)),
    ];
    let pond = [(Vec3::new(8.0, 0.2, 8.0), Some(0.5))];
    for (to, eyes, frozen) in [(0, &fall[..], false), (1, &pond[..], true)] {
        walk.trip(to, settings);
        walk.holds();
        walk.frame();
        walk.frame();
        let stand = walk.scene.zone.as_ref().expect("a zone").stand;
        for &(at, surface) in eyes {
            let eye = at - stand;
            walk.scene.camera_mut().set_view(eye, Vec3::new(1.0, 0.0, 0.2), 0.75);
            let mut seen = None;
            walk.frame_seeing(|packet| seen = Some(packet.clone()));
            let packet = seen.expect("a packet");
            let seconds = shader_time(packet.time_seconds);
            let camera = packet.main_view().expect("a view").camera;
            let twin =
                walk.scene.water_twin().under(camera.position + stand, seconds, walk.scene.water_floor());
            // To a millimetre: the room's river is the twin's test's moved 20 m along, its curve's sums rounded so.
            let near = |got: Option<f32>| match (got, surface) {
                (Some(got), Some(surface)) => (got - surface).abs() < 1e-3,
                (got, surface) => got.is_none() && surface.is_none(),
            };
            let twin = twin.map(|twin| twin.surface_y);
            assert!(near(twin), "the twin at {at}: {twin:?}, not {surface:?}");
            let water = packet.underwater;
            let packet_surface = water.map(|water| water.surface_y + stand.y);
            assert!(near(packet_surface), "the packet at {at}: {packet_surface:?}, not {surface:?}");
            assert!(water.is_none_or(|water| water.frozen == frozen), "at {at}: {water:?}");
            let stats = walk.renderer.stats();
            let (under, dives) = (surface.is_some(), surface.is_some() && !frozen);
            assert_eq!(stats.fog.underwater, under, "at {at}: the water's fog");
            assert_eq!(stats.water.dive_passes, u32::from(dives), "at {at}: the sun's caustics");
            let bends = packet.vfx.distortions.len();
            assert_eq!(bends, usize::from(dives && at.y < surface.unwrap_or(0.0)), "at {at}: the wobble");
        }
    }
}

/// A camera at the nature zone's fall on its own land (M6 Z3), at exact points, the stage standing on the
/// zone's statics as a trip's fight stands it: where the land once left a hollow under the upper reach's last 2 m,
/// a camera 2 m behind a player under the sheet is under the reach's bed, in no water, so no fog and no dive; behind
/// the curtain, over the plunge pool and under the sheet, in none either; in the sheet and in the pool, the water's
/// fog and, by day on Desktop-Low, the dive's caustics.
#[test]
#[ignore = "needs a GPU"]
fn a_camera_behind_the_nature_falls_is_in_no_water_where_the_land_closed_the_hollow() {
    use sapphire_synthetic_zone::nature::land;
    let settings = small_settings();
    let looks = [RoomLook { nature_falls: true, ..RoomLook::default() }];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    let tiers = TierTable::shipped();
    let tier = tiers.tiers().iter().find(|tier| tier.id == TierId::DesktopLow).expect("a tier");
    let _old = walk.content.renderer_rebuilt();
    let mut renderer = Renderer::new(&walk.gpu, FORMAT, tier.render_settings()).expect("renderer");
    walk.content.character(&mut renderer, &walk.gpu).expect("the character");
    walk.renderer = renderer;
    walk.scene.resend_instances();
    walk.scene.set_world_tier(tier.id);
    walk.scene.set_day(12.0, None);
    walk.look_from(Vec3::new(16.0, 2.0, 16.0));
    walk.trip(0, settings);
    walk.holds();
    // The zone's statics, its terrain among them, as a trip's fight stands the stage on them.
    let bytes = walk.content.cooked_bytes(room(0).zone).expect("the room's zone");
    let read = Zone::read(bytes).expect("it reads");
    let simulation = &read.simulation;
    let statics = sapphire_gameplay::zone::zone_statics(None, simulation.terrain.as_ref(), &simulation.water)
        .expect("the statics");
    walk.scene.stand_on(&PhysicsWorld::new(statics, 0).expect("a world"));
    walk.frame();
    walk.frame();
    // `s` metres down the river from the lip and `y` up, in the room: the reach's surface at 3.5 m, the sheet's at
    // 1.26 m 1.5 m down its run and reaching 0.75 m under that, the pool's at −0.5 m.
    let land::Cliff { lip, along, .. } = land::CLIFF;
    let at = |s: f32, y: f32| {
        Vec3::new(lip[0] + along[0] * s - NATURE_CORNER[0], y, lip[1] + along[1] * s - NATURE_CORNER[1])
    };
    let sheet = 3.5 - 4.0 * 1.5 / 1.2f32.hypot(2.4);
    let eyes = [
        (at(-1.5, 1.5), None),
        (at(-0.6, 1.8), None),
        (at(1.5, 0.2), None),
        (at(1.5, 1.0), Some(sheet)),
        (at(1.5, -1.0), Some(-0.5)),
    ];
    let stand = walk.scene.zone.as_ref().expect("a zone").stand;
    for (at, surface) in eyes {
        let eye = at - stand;
        walk.scene.camera_mut().set_view(eye, Vec3::new(1.0, 0.0, 0.2), 0.75);
        let mut seen = None;
        walk.frame_seeing(|packet| seen = Some(packet.clone()));
        let packet = seen.expect("a packet");
        let seconds = shader_time(packet.time_seconds);
        let camera = packet.main_view().expect("a view").camera;
        let twin = walk.scene.water_twin().under(camera.position + stand, seconds, walk.scene.water_floor());
        let near = |got: Option<f32>| match (got, surface) {
            (Some(got), Some(surface)) => (got - surface).abs() < 1e-3,
            (got, surface) => got.is_none() && surface.is_none(),
        };
        let twin = twin.map(|twin| twin.surface_y);
        assert!(near(twin), "the twin at {at}: {twin:?}, not {surface:?}");
        let packet_surface = packet.underwater.map(|water| water.surface_y + stand.y);
        assert!(near(packet_surface), "the packet at {at}: {packet_surface:?}, not {surface:?}");
        let stats = walk.renderer.stats();
        assert_eq!(stats.fog.underwater, surface.is_some(), "at {at}: the water's fog");
        assert_eq!(stats.water.dive_passes, u32::from(surface.is_some()), "at {at}: the sun's caustics");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn closing_a_wet_zone_gives_back_the_stage_and_releases_its_look() {
    let look = RoomLook {
        grid: Some(vec![6.0]),
        reflections: Some(1),
        sky: true,
        water: true,
        day: true,
        weather: Some(ZoneWeather { wetness: 0.25, puddles: 0.5 }),
        ..RoomLook::default()
    };
    let mut walk = Walk::dressed_rooms(SMALL, &[look], no_limits());
    let day = walk.scene.time_of_day().timeline().clone();
    walk.trip(0, small_settings());
    walk.frame_seeing(|packet| assert_eq!(packet.weather.wetness, 0.25));
    assert!(walk.content.zone_sky_material().is_some());
    assert!(!walk.content.water_bodies().is_empty());
    let report = walk.scene.close_zone(&mut walk.content).expect("open").expect("closed");
    assert_eq!(report.held, 0, "{report:?}");
    walk.frame_seeing(|packet| assert_eq!(packet.weather.wetness, 0.0));
    assert_eq!(walk.scene.time_of_day().timeline(), &day);
    assert!(walk.content.zone_sky_material().is_none());
    assert!(walk.content.water_bodies().is_empty());
    assert!(walk.content.probe_hours().is_empty());
    assert!(walk.content.reflection_hours().is_empty());
}

/// A trip brings the look of the zone it arrives in (M5 M6): its probe grid on the renderer in place of the
/// last one's, or none, its day, its sky material and its air; and a zone that names none of them gives the
/// stage its own back. A zone coming next leaves the grid on the renderer the one on stage's until it's arrived
/// in. And a zone that doesn't lead back to the last one lets its pack go.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_brings_the_look_of_the_zone_it_arrives_in() {
    let settings = small_settings();
    let looks = [
        RoomLook {
            grid: Some(vec![6.0]),
            sky: true,
            day: true,
            wind: Some(ZoneWind { direction: [0.0, 0.0, 1.0], strength: 2.5, gustiness: 0.1 }),
            weather: Some(ZoneWeather { wetness: 0.7, puddles: 0.3 }),
            // Always the storm (M6 W8a), from the shipped states.
            weather_plan: Some(CookedWeatherPlan {
                states: include_str!("../../../../content/weather/presets.weather.ron").to_owned(),
                seed: 0,
                schedule: vec![WeatherSlot {
                    from: 0.0,
                    states: vec![WeatherChoice { state: "storm".to_owned(), weight: 1 }],
                }],
                regions: Vec::new(),
                overrides: Vec::new(),
            }),
            ..RoomLook::default()
        },
        RoomLook { grid: Some(vec![12.0, 18.0]), ..RoomLook::default() },
        RoomLook {
            fog: Some(ZoneFog { density: 2.0, height_base: Some(1.5) }),
            weather: Some(ZoneWeather { wetness: 0.25, puddles: 0.5 }),
            ..RoomLook::default()
        },
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let (stage_day, stage_wind) = (walk.scene.time_of_day().timeline().clone(), walk.scene.wind);
    let packet = |walk: &mut Walk| {
        // What the grid's change reaches is on the renderer from the frame after the arrival's.
        walk.frame();
        let mut seen = None;
        walk.frame_seeing(|packet| seen = Some(packet.clone()));
        seen.expect("a packet")
    };

    // The stage's own weather, which a zone with a plan replaces and one without gives back.
    let shipped = sapphire_world::weather::default_weather();
    let stage_plan = WeatherPlan::always(shipped.state("mist").expect("shipped"));
    walk.scene.set_weather_plan(shipped, Some(stage_plan.clone()));
    let first_uses = walk.renderer.stats().pipelines.first_use_builds;
    walk.trip(0, settings);
    let in_first = packet(&mut walk);
    let on_renderer = |walk: &Walk| {
        let ambient = walk.renderer.stats().ambient;
        ambient.grid.then_some(ambient.keys)
    };
    assert_eq!(walk.content.probe_hours(), [6.0], "its grid's on the renderer");
    assert_eq!(on_renderer(&walk), Some(1));
    assert_eq!(walk.content.zone_probe_grid().map(|grid| grid.key_hours.len()), Some(1));
    assert_eq!(walk.scene.time_of_day().timeline(), &lookdev::day(), "its day");
    assert!(in_first.sky_material.is_some(), "its sky");
    assert_eq!(in_first.sky_material, walk.content.zone_sky_material());
    // Its wind, which its weather plan's storm blows harder but never turns.
    assert_eq!((walk.scene.wind.strength, in_first.wind.global.direction), (2.5, Vec3::Z), "its wind");
    // Its plan's storm, whose shares lie over its fixed weather (M6 Y2, m6-plan §3), arrived in soaked.
    assert_eq!((in_first.weather.wetness, in_first.weather.puddles), (1.0, 1.0), "its plan's weather");
    let storm = walk.scene.weather_system().document().state("storm");
    assert_eq!(walk.scene.weather_system().stats().state, storm, "its weather plan, arrived in at once");
    assert_eq!(walk.scene.weather_system().stats().transition, 1.0);
    assert!(in_first.wind.global.strength > 2.5, "the storm's wind over its own");
    let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
    assert_eq!(built, 0, "its wet surfaces (M5 L4) built as it came, none on its frames");

    // The next one coming leaves the grid as it is.
    walk.scene.prefetch_exits(&mut walk.content, settings);
    let mut frames = 0;
    while walk.scene.zone_load(room(1).zone) != ZoneLoad::Ready {
        walk.frame();
        frames += 1;
        assert!(frames < 100_000, "it never came");
        std::thread::sleep(Duration::from_micros(100));
    }
    walk.frame();
    assert_eq!(walk.content.probe_hours(), [6.0], "the grid on stage stays until the next is arrived in");
    assert_eq!(on_renderer(&walk), Some(1));

    walk.trip(1, settings);
    let in_second = packet(&mut walk);
    assert_eq!(walk.content.probe_hours(), [12.0, 18.0], "the next zone's grid replaced it");
    assert_eq!(on_renderer(&walk), Some(2));
    assert_eq!(walk.scene.time_of_day().timeline(), &stage_day, "the stage's own day again");
    assert_eq!(in_second.sky_material, None, "and the app's sky, which this stage has none of");
    assert_eq!(walk.scene.wind, stage_wind);
    // The stage's mist, back, damp from its last six hours (M6 Y2).
    assert!((in_second.weather.wetness - 0.3).abs() < 1e-4, "{:?}", in_second.weather);
    let mist = walk.scene.weather_system().document().state("mist");
    assert_eq!(
        walk.scene.weather_system().plan(),
        Some(&stage_plan),
        "no plan of its own: the stage's again"
    );
    assert_eq!(walk.scene.weather_system().stats().state, mist);
    let (server, _) = walk.content.streaming_parts();
    assert!(matches!(server.mount_state(&room_pack(0)), MountState::Unmounted), "room 1 doesn't lead back");

    let first_uses = walk.renderer.stats().pipelines.first_use_builds;
    walk.trip(2, settings);
    let in_third = packet(&mut walk);
    assert!(walk.content.probe_hours().is_empty(), "a zone with no grid takes the last one's off");
    assert!(walk.content.zone_probe_grid().is_none());
    // The renderer's own copy too, though the last zone's pack, and the grid with it, went at the arrival.
    assert_eq!(on_renderer(&walk), None);
    assert_eq!(in_third.fog.near.density, 2.0 * in_second.fog.near.density, "its fog, twice the day's");
    assert_eq!(in_third.fog.height.density, 2.0 * in_second.fog.height.density);
    // Its weather (M5 L4), taken at the arrival, which a trip's wipe covers.
    assert_eq!((in_third.weather.wetness, in_third.weather.puddles), (0.25, 0.5), "its weather");
    let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
    assert_eq!(built, 0, "wet again, building nothing");
    assert_eq!(in_third.fog.height.base, 1.5, "on its floor");

    walk.trip(0, settings);
    let again = packet(&mut walk);
    assert_eq!(walk.content.probe_hours(), [6.0], "and back");
    assert_eq!(again.fog.near.density, in_first.fog.near.density);
    assert!(again.sky_material.is_some());
}

/// A trip keeps the tool's moon in its phase (`--moon-phase`, M6 V11; V11's review): the coming zone's day keys
/// none, yet the trip declares the sky's optics variants for it, so its first frames under the crescent build none.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_declares_the_optics_of_the_tools_moon() {
    let settings = small_settings();
    let looks = [RoomLook::default(), RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    // Midnight, the shipped day's moon high.
    walk.scene.time_of_day_mut().clock_mut().set_hours(0.0);
    walk.scene.set_moon_phase(Some(MoonPhase(0.3)));
    // The stage draws no optics while the zone comes, as the app's warm of the scene would own them: what draws
    // on arrival is the trip's to declare.
    walk.scene.set_sky_optics(false);
    let first_uses = walk.renderer.stats().pipelines.first_use_builds;
    walk.trip(0, settings);
    walk.scene.set_sky_optics(true);
    walk.frame();
    walk.frame();
    assert!(walk.renderer.stats().sky.moon_phase, "the crescent draws through the optics' variants");
    let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
    assert_eq!(built, 0, "the tool's moon's optics built as the zone came");
}

/// The shipped weather with a storm that strikes nothing. A test that counts the pipelines first used from before a
/// zone comes holds its storm's rain and sky off on those frames, but a strike there draws its bolt too, and one
/// lands when a slow machine takes about 1,500 of them.
fn weather_without_strikes() -> Arc<WeatherDocument> {
    let shipped = sapphire_world::weather::default_weather();
    let storm = shipped.state("storm").expect("shipped");
    let rate = shipped.states()[storm].lightning.expect("the storm strikes").per_minute;
    let text = shipped.to_ron().expect("it writes");
    let quiet = text.replace(&format!("per_minute: {rate:?}"), "per_minute: 0.0");
    Arc::new(WeatherDocument::from_ron(&quiet).expect("it reads"))
}

/// The tool's weather plan over a zone's (M6 Y9, the sandbox's `--weather-plan`): laid before a trip, it holds
/// across the arrival, whose own plan waits beneath it, and the trip declares what it may show beside the zone's
/// own (the storm's wet surfaces, rain and sky), so the zone's first frames build none of it; taken off, the zone's
/// own plan is the weather's again at once.
#[test]
#[ignore = "needs a GPU"]
fn the_tools_weather_plan_holds_over_a_zones_and_gives_it_back() {
    let settings = small_settings();
    let looks = [RoomLook {
        // Always the mist, from the shipped states: nothing falls, wets or storms.
        weather_plan: Some(CookedWeatherPlan {
            states: include_str!("../../../../content/weather/presets.weather.ron").to_owned(),
            seed: 0,
            schedule: vec![WeatherSlot {
                from: 0.0,
                states: vec![WeatherChoice { state: "mist".to_owned(), weight: 1 }],
            }],
            regions: Vec::new(),
            overrides: Vec::new(),
        }),
        ..RoomLook::default()
    }];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let document = weather_without_strikes();
    let (storm, mist) = (document.state("storm"), document.state("mist"));
    let tool = WeatherSetup { document, plan: WeatherPlan::always(storm.expect("shipped")) };
    walk.scene.set_tool_weather_plan(Some(tool.clone()));
    assert_eq!(walk.scene.tool_weather_plan(), Some(&tool));
    // The storm's rain and deck draw with no zone open too, on frames the app's warm of the scene owns, so the walk
    // holds both off while the zone comes, as the override's test does, and the storm strikes nothing: what falls
    // and draws on arrival is the trip's to declare.
    assert!(!walk.scene.weather_system().may_strike(), "no bolt on the frames before it comes");
    walk.scene.set_precipitation(false);
    walk.scene.set_storm_sky(false);
    let first_uses = walk.renderer.stats().pipelines.first_use_builds;
    walk.trip(0, settings);
    walk.scene.set_precipitation(true);
    walk.scene.set_storm_sky(true);
    walk.frame();
    walk.frame();
    let system = walk.scene.weather_system();
    assert_eq!(system.plan(), Some(&tool.plan), "the tool's plan holds over the zone's");
    assert_eq!(system.stats().state, storm);
    let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
    assert_eq!(built, 0, "the storm's surfaces, rain and sky declared as the zone came");
    walk.scene.set_tool_weather_plan(None);
    walk.frame();
    assert!(walk.scene.tool_weather_plan().is_none());
    assert_eq!(walk.scene.weather_system().stats().state, mist, "the zone's own plan, back at once");
}

/// Two distant gates share a pack. A trip or restart must settle the selected cells even after the
/// other gate was fully prefetched, and a speculative request cannot change the selection.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_settles_the_selected_gate_or_checkpoint() {
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &[RoomLook::default()], no_limits());
    let target = |name: &str| ZoneTarget { arrive: sapphire_core::Name::new(name).as_u64(), ..room(1) };
    let bytes = SyntheticZone::SMALL
        .dressed_zone_pack(1, vec![], vec![], |zone| {
            for (name, x) in [("west", 16.0), ("east", 240.0)] {
                zone.simulation.spawners.push(sapphire_zone::CookedSpawner {
                    name: name.into(),
                    id: target(name).arrive,
                    position: [x, 0.0, 16.0],
                    yaw_degrees: 0.0,
                    spawns: "player".into(),
                    patrol: None,
                });
            }
            zone.simulation.spawners.sort_by_key(|s| s.id);
            zone.simulation.checkpoints.push(sapphire_zone::CookedCheckpoint {
                name: "home".into(),
                id: target("home").arrive,
                position: [240.0, 0.0, 240.0],
                yaw_degrees: 0.0,
                volume: sapphire_zone::CookedVolume::Box { half_extents: [1.0; 3] },
            });
        })
        .expect("a pack");
    source.insert(&room_pack(1), bytes);
    let settings = StreamSettings::MOBILE;
    let ready = |walk: &mut Walk| {
        for _ in 0..10_000 {
            if walk.scene.zone_load(room(1).zone) != ZoneLoad::Waiting {
                break;
            }
            walk.frame();
            std::thread::sleep(Duration::from_micros(100));
        }
        assert_eq!(walk.scene.zone_load(room(1).zone), ZoneLoad::Ready);
    };
    walk.scene.prefetch_zone(target("west"), settings);
    walk.scene.select_zone(target("east"), settings, &mut walk.content);
    ready(&mut walk);
    for name in ["west", "east", "home"] {
        walk.scene.select_zone(target(name), settings, &mut walk.content);
        assert_eq!(walk.scene.zone_load(room(1).zone), ZoneLoad::Waiting);
        walk.scene.prefetch_zone(target("west"), settings);
        ready(&mut walk);
        walk.scene.select_zone(target(name), settings, &mut walk.content);
        assert_eq!(walk.scene.zone_load(room(1).zone), ZoneLoad::Ready);
    }
    let arrived = walk.scene.arrive_in_zone(room(1).zone, &mut walk.content).expect("ready");
    assert_eq!(arrived.focus, Vec3::new(240.0, 0.0, 240.0));
    let mut cells = Vec::new();
    for _ in 0..1_000 {
        walk.frame_seeing(|packet| cells.extend(packet.instances.cells.iter().map(|(_, entry)| entry.cell)));
        if walk.scene.zone_settled() {
            break;
        }
    }
    assert!(walk.scene.zone_settled());
    assert!(cells.contains(&63) && !cells.contains(&0) && !cells.contains(&56), "{cells:?}");
}

/// A tier change reaches a zone already coming (fixes after M6 Z3's review): asked for under one tier's streaming and
/// ready, then asked again under another's, as the trip after a tier change at a pause asks for an exit prefetched
/// before it, it arrives streaming the new tier's way.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_already_coming_streams_as_the_tier_it_arrives_under() {
    let looks = [RoomLook::default(), RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let before = StreamSettings { proxies: true, ..small_settings() };
    walk.scene.prefetch_zone(room(1), before);
    for _ in 0..100_000 {
        if walk.scene.zone_load(room(1).zone) == ZoneLoad::Ready {
            break;
        }
        walk.frame();
        std::thread::sleep(Duration::from_micros(100));
    }
    assert_eq!(walk.scene.zone_load(room(1).zone), ZoneLoad::Ready, "it came under the first tier");
    let after =
        StreamSettings { activate: 24.0, load: 40.0, release: 56.0, proxies: false, ..small_settings() };
    walk.trip(1, after);
    assert_eq!(walk.scene.stream_settings(), Some(after), "the tier it arrived under");
}

/// `--precipitation off` takes only what falls (M6 Z3; it had taken the roofs too): a trip into a roofed zone in the
/// snow, with the rain and snow off on the content and the scene, still lays the zone's shelter in the frame, which the
/// wet surfaces, the cover and the characters' weather read, so the snow lying in the open leaves the roofed ground
/// bare; and nothing falls.
#[test]
#[ignore = "needs a GPU"]
fn precipitation_off_keeps_the_roofs_shelter() {
    let looks = [RoomLook { roof: true, ..RoomLook::default() }, RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let shipped = sapphire_world::weather::default_weather();
    let snow = WeatherPlan::always(shipped.state("snow").expect("shipped"));
    walk.scene.set_tool_weather_plan(Some(WeatherSetup { document: shipped, plan: snow }));
    walk.content.without_precipitation();
    walk.scene.set_precipitation(false);
    walk.trip(0, small_settings());
    walk.frame();
    let mut seen = None;
    walk.frame_seeing(|packet| seen = Some(packet.clone()));
    let packet = seen.expect("a packet");
    assert!(packet.weather.snow > 0.5, "the snow lies: {:?}", packet.weather);
    assert!(packet.precipitation.layers.iter().all(Option::is_none), "nothing falls");
    let shelter = packet.precipitation.shelter.as_ref().expect("the zone's shelter, though nothing falls");
    let roofed = shelter.height_at(8.0, 16.0).expect("under the roof");
    assert!((roofed - ROOF_HEIGHT).abs() < 0.05, "the roof's height: {roofed}");
    assert_eq!(shelter.height_at(24.0, 16.0), None, "open sky past its edge");
}

/// A trip into a zone with no weather of its own declares the wet surfaces (M6 Y2) when the weather it keeps may
/// wet it: the stage's own plan, which a zone naming none gives back, and a story flag's override, which a trip
/// keeps; the rain (M6 W6) when it may fall, and the sky's storm variants (M6 Y4) when it may storm. Either way no
/// wet, falling or storm pipeline is a first use on its frames.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_declares_the_wet_surfaces_of_the_weather_it_keeps() {
    let settings = small_settings();
    let looks = [RoomLook::default(), RoomLook::default()];
    let packet = |walk: &mut Walk| {
        walk.frame();
        let mut seen = None;
        walk.frame_seeing(|packet| seen = Some(packet.clone()));
        seen.expect("a packet")
    };
    let shipped = sapphire_world::weather::default_weather();

    // The stage's own mist, which the zone, naming no plan, gives back.
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let mist = WeatherPlan::always(shipped.state("mist").expect("shipped"));
    walk.scene.set_weather_plan(Arc::clone(&shipped), Some(mist));
    let first_uses = walk.renderer.stats().pipelines.first_use_builds;
    walk.trip(0, settings);
    let arrived = packet(&mut walk);
    assert!(arrived.weather.wetness > 0.29, "the mist's damp: {:?}", arrived.weather);
    let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
    assert_eq!(built, 0, "the stage's plan's wet surfaces built as the zone came");

    // A storm a story flag holds, with no plan at all. Its rain falls and its deck draws (M6 Y4) with no zone open
    // too, on frames the app's warm of the scene owns (`Scene::prewarm`), so the walk holds both off while the zone
    // comes: what falls and draws on arrival is the trip's to declare. The storm strikes nothing on those frames.
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let storm = shipped.state("storm").expect("shipped");
    walk.scene.set_weather_plan(weather_without_strikes(), None);
    let held = WeatherOverride { state: storm, seconds: None };
    walk.scene.weather_system_mut().set_override(Some(held)).expect("a state");
    assert!(!walk.scene.weather_system().may_strike(), "no bolt on the frames before it comes");
    let first_uses = walk.renderer.stats().pipelines.first_use_builds;
    walk.scene.set_precipitation(false);
    walk.scene.set_storm_sky(false);
    walk.trip(0, settings);
    walk.scene.set_precipitation(true);
    walk.scene.set_storm_sky(true);
    let arrived = packet(&mut walk);
    assert!(arrived.weather.wetness > 0.0, "the storm wets it: {:?}", arrived.weather);
    assert!(arrived.precipitation.layers.iter().any(Option::is_some), "the storm's rain falls");
    assert!(arrived.storm.deck.cover > 0.0, "the storm's deck draws");
    let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
    assert_eq!(built, 0, "the override's wet surfaces, rain or storm sky built as the zone came");
}

/// A trip into a zone whose weather may strike (M6 W8b, Z3) declares the lightning's bolt with the zone's own draws,
/// so a strike on its first frames builds nothing, and from the frame its plan is read the stage asks for the
/// thunder ([`Scene::may_thunder`]), so an app's audio has it decoding while the zone comes rather than from the
/// arrival; and for its ambience's cues (M6 U7, line 51: [`Scene::coming_sounds`]), as it does the thunder. A trip
/// into a zone that can't strike declares none of it and asks for no thunder.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_into_a_storm_declares_the_bolt_and_asks_for_the_thunder_as_it_comes() {
    let settings = small_settings();
    let storm = RoomLook {
        // Always the storm, from the shipped states: its lightning strikes.
        weather_plan: Some(CookedWeatherPlan {
            states: include_str!("../../../../content/weather/presets.weather.ron").to_owned(),
            seed: 0,
            schedule: vec![WeatherSlot {
                from: 0.0,
                states: vec![WeatherChoice { state: "storm".to_owned(), weight: 1 }],
            }],
            regions: Vec::new(),
            overrides: Vec::new(),
        }),
        bed: Some(BED),
        ..RoomLook::default()
    };
    const BED: AssetId = AssetId::from_bytes([0x7a; 16]);
    let looks = [storm, RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    assert!(!walk.scene.may_thunder(), "no weather that strikes yet");
    assert!(walk.scene.ambience_cues().is_empty(), "no thunder, and no zone's sound");

    // The storm's zone coming: the thunder is asked for before it's arrived in.
    walk.scene.prefetch_zone(room(0), settings);
    let mut frames = 0;
    while walk.scene.zone_load(room(0).zone) != ZoneLoad::Ready {
        walk.frame();
        frames += 1;
        assert!(frames < 100_000, "it never came");
        std::thread::sleep(Duration::from_micros(100));
    }
    assert!(!walk.scene.weather_system().may_strike(), "the stage's own weather still can't strike");
    assert!(walk.scene.may_thunder(), "the zone coming may");
    assert!(walk.scene.sound().ambience.is_none(), "its sounds aren't the stage's yet");
    assert_eq!(walk.scene.coming_sounds().count(), 1);
    let asked = [crate::audio::THUNDER_CUE, BED];
    assert_eq!(walk.scene.ambience_cues(), asked, "so the thunder and its bed are asked for");

    // Arrived in, a strike straight ahead draws its bolt with nothing built on its frames.
    let first_uses = walk.renderer.stats().pipelines.first_use_builds;
    walk.trip(0, settings);
    // Arrived, the stage's weather is the zone's, and declares the bolt for a renderer made from here on, as a load's
    // does (`EffectPipelines::zone_starts`); the zone's draws keep none of it.
    assert!(walk.scene.declared_pipelines(&()).effect_meshes, "the bolt declared by the stage's weather");
    assert!(!walk.content.pipeline_inventory().effect_meshes, "and not kept with the zone's draws");
    let mut now = 0.0;
    walk.frame_seeing(|packet| now = packet.time_seconds);
    walk.scene.strike(Strike { at: now + 0.01, bearing: 0.0, distance: 400.0 });
    let mut bolts = 0;
    for _ in 0..10 {
        walk.frame();
        bolts = bolts.max(walk.renderer.stats().vfx.meshes);
    }
    assert!(walk.scene.lightning_stats().strikes > 0, "the strike fell");
    assert!(bolts > 0, "and its bolt drew");
    let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
    assert_eq!(built, 0, "the bolt's pipelines built as the zone came");
    assert!(walk.scene.may_thunder());

    // No new strikes. A bolt and thunder from before the trip can still be playing.
    walk.trip(1, settings);
    for _ in 0..360 {
        if !walk.scene.may_thunder() && !walk.scene.declared_pipelines(&()).effect_meshes {
            break;
        }
        walk.frame();
    }
    assert!(!walk.scene.declared_pipelines(&()).effect_meshes, "no bolt declared");
    assert!(!walk.scene.may_thunder());
    assert!(!walk.scene.ambience_cues().contains(&crate::audio::THUNDER_CUE));
}

/// The kinds of zone a trip may go into (M6 line 51), one of each: a zone whose plan always shows one of the shipped
/// weather states, for each (the cold's snow, blizzard, hail and aurora; the storm's and the hail's lightning; the
/// wet's drizzle and rain; and the rest), one wet by its fixed weather alone (the proving hub's), one with a pond,
/// one with plants, one whose ambience lays motes (the lantern ward's pollen) and one that places an effect (the
/// ward's embers).
fn kinds_of_zone() -> Vec<(String, RoomLook)> {
    let always = |state: &str| CookedWeatherPlan {
        states: include_str!("../../../../content/weather/presets.weather.ron").to_owned(),
        seed: 0,
        schedule: vec![WeatherSlot {
            from: 0.0,
            states: vec![WeatherChoice { state: state.to_owned(), weight: 1 }],
        }],
        regions: Vec::new(),
        overrides: Vec::new(),
    };
    let shipped = sapphire_world::weather::default_weather();
    let mut kinds: Vec<(String, RoomLook)> = shipped
        .states()
        .iter()
        .map(|state| {
            let look = RoomLook { weather_plan: Some(always(&state.name)), ..RoomLook::default() };
            (state.name.clone(), look)
        })
        .collect();
    let wet = ZoneWeather { wetness: 0.7, puddles: 0.3 };
    kinds.push(("wet".to_owned(), RoomLook { weather: Some(wet), ..RoomLook::default() }));
    kinds.push(("pond".to_owned(), RoomLook { water: true, ..RoomLook::default() }));
    kinds.push(("plants".to_owned(), RoomLook { foliage: true, ..RoomLook::default() }));
    kinds.push(("motes".to_owned(), RoomLook { motes: Some("ambient_pollen"), ..RoomLook::default() }));
    kinds.push(("placed".to_owned(), RoomLook { placed: Some("ember_drift"), ..RoomLook::default() }));
    kinds
}

/// What [`Walk::play_what_it_starts`] saw: whether it laid each thing the zone may start, and the most of each the
/// renderer drew in a frame of it.
#[derive(Clone, Copy, Debug, Default)]
struct Played {
    /// A strike, a breath, a swimmer's splash and the shipped leaves and petals, as the zone may start them.
    struck: bool,
    breathed: bool,
    splashed: bool,
    shed: bool,
    sprites: u32,
    banded_sprites: u32,
    meshes: u32,
    mesh_particles: u32,
    stateless: u32,
}

impl Walk {
    /// The walk on `tier`, as an app's change of tier makes it: a renderer of its settings, warmed for nothing yet,
    /// with the character on it, the content's budgets and the world's caps.
    fn on_tier(&mut self, tier: TierId) {
        let tiers = TierTable::shipped();
        let tier = tiers.get(tier);
        let _old = self.content.renderer_rebuilt();
        let mut renderer = Renderer::new(&self.gpu, FORMAT, tier.render_settings()).expect("renderer");
        let (mesh, _) = self.content.character(&mut renderer, &self.gpu).expect("the character");
        self.scene.set_character_mesh(mesh);
        self.renderer = renderer;
        self.content.set_tier(tier);
        self.scene.resend_instances();
        self.scene.set_world_tier(tier.id);
        self.scene.follow_render_settings(&tier.render_settings());
    }

    /// The effects' families a renderer made now declares, as `[effects, bands, mesh bands, strip bands, meshes,
    /// decals, distortion, stateless]`: the content's and the stage's together, as the app declares them.
    fn declared_effects(&self) -> [bool; 8] {
        let mut declared = self.content.pipeline_inventory();
        declared.add(&self.scene.declared_pipelines(&()));
        [
            declared.effects,
            declared.effect_bands,
            declared.effect_mesh_bands,
            declared.effect_strip_bands,
            declared.effect_meshes,
            declared.decals,
            declared.distortion,
            declared.stateless_effects,
        ]
    }

    /// Plays what the zone on stage may start where a camera sees it, from 3 m behind and 2 m over the character
    /// at its stand (the zone's origin) toward its pond: a strike ahead where its weather may strike, the
    /// character's breath where the air may turn cold (frames until it puffs, and five after), a swimmer splashing
    /// into the pond where it has one, the shipped leaves and petals ahead where it has plants that may shed (the
    /// synthetic ones name none of their own, and a trip declares what plants shed by their having any), and its
    /// motes and placed effects as they come, over at least ten frames.
    fn play_what_it_starts(&mut self) -> Played {
        let eye = Vec3::new(-3.0, 2.0, -3.0);
        let looking = (Vec3::new(8.0, 0.5, 8.0) - eye).normalize();
        self.scene.camera_mut().set_view(eye, looking, 0.9);
        let mut played = Played::default();
        let mut now = 0.0;
        self.frame_seeing(|packet| now = packet.time_seconds);
        if self.scene.weather_system().may_strike() {
            self.scene.strike(Strike { at: now + 0.01, bearing: 0.0, distance: 400.0 });
            played.struck = true;
        }
        // The middle of the pond, 8 m across at the room's corner, its surface half a metre up (`pond`).
        let pond = Vec3::new(8.0, 0.5, 8.0);
        if self.scene.draws_water_at(pond) {
            self.scene.mark_water(WaterMark::Enter, pond, 0.0);
            played.splashed = true;
        }
        let zone = self.scene.zone.as_ref().expect("a zone").streamer.zone();
        let planted = self.content.read(zone).is_some_and(|zone| zone.presentation.foliage.is_some());
        if planted && self.scene.shedding_on {
            for effect in ["falling_leaf", "petal"] {
                let id = self.scene.world_effects.find(effect).expect("a shipped effect");
                let at = sapphire_vfx::Placement::at(eye + looking * 3.0);
                assert!(self.scene.world_effects.spawn(id, at).is_some(), "room for {effect}");
            }
            played.shed = true;
        }
        played.breathed = self.scene.may_breathe();
        let (mut puffed, mut splashes) = (None, 0);
        for frame in 0..600 {
            self.frame();
            let vfx = self.renderer.stats().vfx;
            played.sprites = played.sprites.max(vfx.sprites);
            played.banded_sprites = played.banded_sprites.max(vfx.banded_sprites);
            played.meshes = played.meshes.max(vfx.meshes);
            played.mesh_particles = played.mesh_particles.max(vfx.mesh_particles);
            played.stateless = played.stateless.max(vfx.stateless_written);
            splashes = splashes.max(self.scene.wake_stats().splashes);
            if self.scene.breath_stats().puffs > 0 {
                puffed = puffed.or(Some(frame));
            }
            if frame >= 10 && (!played.breathed || puffed.is_some_and(|at| frame >= at + 5)) {
                break;
            }
        }
        if played.struck {
            assert!(self.scene.lightning_stats().strikes > 0, "the strike fell: {played:?}");
        }
        if played.splashed {
            assert!(splashes > 0, "the splash spawned: {played:?}");
        }
        played
    }
}

/// Everything a zone's arrival or its weather may start is declared before its first use (M6 Z1c's rule, line 51):
/// a trip into each kind of zone ([`kinds_of_zone`]) from a stage with none open, on each tier's renderer, builds
/// nothing on first use as it arrives and then plays what it may ([`Walk::play_what_it_starts`]), each seen drawn:
/// the lightning's bolt (M6 W8b), the breath (M6 Y7), a swimmer's splash (M6 W5), the leaves and petals (M6 G5,
/// N16), the motes (M6 V9) and the placed effect (M6 N9), with the rain, snow, hail, sand, cover, wet and sky its
/// weather draws. Before line 51 a trip into the cold built the breath on first use, and one into a pond the splash.
/// Each kind's Desktop-High trip also holds the effects a renderer made after it declares to those one made after the
/// zone's load declares, a load beside each. Every tier on a hardware GPU (68 trips and 17 loads, about 20 to 30 s on
/// Metal); on a software rasterizer (CI's lavapipe and WARP shards, where the stage's GPU tests run) Desktop-High's
/// alone, the tier with the most to declare: 17 trips and 17 loads.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_into_each_kind_of_zone_builds_nothing_for_what_it_starts() {
    let settings = small_settings();
    let bare = Walk::dressed_rooms(SMALL, &[RoomLook::default(), RoomLook::default()], no_limits());
    let software = bare.gpu.caps().adapter.device_type == wgpu::DeviceType::Cpu;
    drop(bare);
    let tiers = if software { &TierId::ALL[..1] } else { &TierId::ALL[..] };
    assert_eq!(tiers[0], TierId::DesktopHigh);
    for &tier in tiers {
        for (kind, look) in kinds_of_zone() {
            let (motes, placed) = (look.motes.is_some(), look.placed.is_some());
            let looks = [look, RoomLook::default()];
            let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
            walk.on_tier(tier);
            walk.look_from(Vec3::new(16.0, 0.0, 16.0));
            // The bare stage's own first frames, which nothing warmed.
            walk.frame();
            walk.frame();
            let first_uses = walk.renderer.stats().pipelines.first_use_builds;
            walk.trip(0, settings);
            // Once, the effects a renderer made after this trip declares, against one made after the zone's load.
            if tier == TierId::DesktopHigh {
                let mut loaded = Walk::dressed_rooms(SMALL, &looks, no_limits());
                loaded.on_tier(tier);
                let figure = loaded.scene.figure();
                let show = ZoneShow {
                    stem: "room_0",
                    at: "16, 0, 16, 0",
                    walk: None,
                    settings,
                    pose: RenderPose::default(),
                    figure,
                };
                let stood =
                    loaded.scene.stand_in_zone(show, &mut loaded.content, &mut loaded.renderer, &loaded.gpu);
                stood.expect("stood in");
                assert_eq!(walk.declared_effects(), loaded.declared_effects(), "into {kind}");
            }
            let played = walk.play_what_it_starts();
            let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
            let report = walk.renderer.first_use_report();
            assert_eq!(built, 0, "{tier}, into {kind}: {played:?}\n{report}");
            // Each thing it may start drew, so what it draws through was asked for.
            let drew = [
                (played.struck, played.meshes > 0, "the bolt"),
                (played.breathed, played.banded_sprites > 0, "the breath"),
                (played.splashed, played.sprites > 0, "the splash"),
                (played.shed, played.mesh_particles > 0, "the leaves"),
                (motes, played.stateless > 0, "the motes"),
                (placed, played.sprites > 0, "the placed effect"),
            ];
            for (started, drawn, what) in drew {
                assert!(!started || drawn, "{tier}, into {kind}: {what} drew nothing: {played:?}");
            }
        }
    }
}

/// A trip into a zone naming no weather of its own keeps the cold a story flag's override or a tool's plan holds
/// (M6 Y7, line 51: `Carried::chills`), and declares the breath for it: the first puff after its arrival builds
/// nothing. The camera stands far off while it comes, so no character breathes on the bare stage's frames and builds
/// the breath before the zone is in.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_declares_the_breath_of_the_cold_it_keeps() {
    let settings = small_settings();
    let looks = [RoomLook::default(), RoomLook::default()];
    let shipped = sapphire_world::weather::default_weather();
    for kept in ["an override", "a tool's plan"] {
        let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
        let snow = shipped.state("snow").expect("shipped");
        if kept == "an override" {
            let held = WeatherOverride { state: snow, seconds: None };
            walk.scene.weather_system_mut().set_override(Some(held)).expect("a state");
        } else {
            let plan = WeatherPlan::always(snow);
            walk.scene.set_tool_weather_plan(Some(WeatherSetup { document: Arc::clone(&shipped), plan }));
        }
        let far = Vec3::new(400.0, 60.0, 400.0);
        walk.scene.camera_mut().set_view(far, Vec3::NEG_Y, 0.9);
        walk.trip(0, settings);
        assert_eq!(walk.scene.breath_stats().puffs, 0, "{kept}: nobody breathed while it came");
        assert!(walk.scene.may_breathe(), "{kept}: the cold kept");
        let first_uses = walk.renderer.stats().pipelines.first_use_builds;
        let played = walk.play_what_it_starts();
        assert!(played.breathed && played.banded_sprites > 0, "{kept}: the breath drew: {played:?}");
        let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
        let report = walk.renderer.first_use_report();
        assert_eq!(built, 0, "{kept}: the breath built as the zone came\n{report}");
    }
}

/// A trip into a zone whose lights have beams (M6 V10) declares their pipeline, so its first frames build nothing;
/// and each cooked beam reaches the frame as its light's: at its place, a point light's straight down, lit as the
/// light is times its strength (V10's review).
#[test]
#[ignore = "needs a GPU"]
fn a_trip_into_a_zone_with_beams_builds_nothing_and_places_them_as_their_lights() {
    let settings = small_settings();
    let looks = [RoomLook { beams: true, ..RoomLook::default() }, RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let first_uses = walk.renderer.stats().pipelines.first_use_builds;
    walk.trip(0, settings);
    walk.frame();
    let mut seen = None;
    walk.frame_seeing(|packet| seen = Some(packet.clone()));
    let packet = seen.expect("a packet");
    assert!(!packet.beams.is_empty(), "its beams reach the frame");
    assert_eq!(packet.beams.len(), packet.lights.len(), "one a light");
    for beam in &packet.beams {
        let light = packet
            .lights
            .iter()
            .find(|light| light.position.distance(beam.position) < 1e-4)
            .unwrap_or_else(|| panic!("a beam at a light: {beam:?}"));
        assert!(beam.direction.abs_diff_eq(Vec3::NEG_Y, 1e-5), "a point light's, down: {beam:?}");
        let cone = sapphire_zone::beams::POINT_DEGREES.to_radians();
        assert!((beam.half_angle - cone).abs() < 1e-5, "a point light's cone: {beam:?}");
        assert_eq!((beam.length, beam.radius, beam.softness), (3.0, 0.1, 0.6));
        assert!(
            beam.light.abs_diff_eq(light.color * light.intensity * 0.5, 1e-4),
            "lit as its light: {beam:?}"
        );
    }
    assert_eq!(walk.renderer.stats().beams.pipelines, 1, "their pipeline");
    let built = walk.renderer.stats().pipelines.first_use_builds - first_uses;
    assert_eq!(built, 0, "declared as the zone came: no first use");
}

/// A zone whose air is lit in froxels has its frames ask for them with its sun share, and one that doesn't, none
/// (M6 V14a); the stage's `Scene::set_froxels` says for every zone, and `Scene::set_froxel_sun_share` gives the
/// share in place of the zone's.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_that_opts_in_has_its_frames_light_froxels() {
    let settings = small_settings();
    let lit = Some(ZoneFroxels { sun_share: 0.3 });
    let looks = [RoomLook { froxels: lit, ..RoomLook::default() }, RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let asks = |walk: &mut Walk| {
        let mut seen = None;
        walk.frame_seeing(|packet| seen = Some(packet.froxels));
        seen.expect("a packet").map(|air| air.sun_share)
    };
    for (to, air) in [(0, Some(0.3)), (1, None), (0, Some(0.3))] {
        walk.trip(to, settings);
        walk.frame();
        assert_eq!(asks(&mut walk), air, "room {to}");
    }
    walk.scene.set_froxel_sun_share(Some(0.7));
    assert_eq!(asks(&mut walk), Some(0.7), "the stage's share");
    walk.scene.set_froxel_sun_share(None);
    walk.scene.set_froxels(Some(false));
    assert_eq!(asks(&mut walk), None, "the stage's off");
    walk.trip(1, settings);
    walk.frame();
    walk.scene.set_froxels(Some(true));
    assert_eq!(asks(&mut walk), Some(0.0), "the stage's on, in a zone that doesn't opt in: no share");
    walk.scene.set_froxels(None);
    assert_eq!(asks(&mut walk), None, "the zone's again");
}

/// A trip keeps the volumes of the zone it arrives in, atmosphere and wind (M6 Y1b). An arrival takes the next
/// zone's look before it closes the last, so the close mustn't take them again: V1 left that in every trip, so a
/// trip into a zone with atmosphere volumes arrived with none.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_keeps_the_volumes_of_the_zone_it_arrives_in() {
    let settings = small_settings();
    let looks = [
        RoomLook { atmosphere: atmosphere(2), wind_volumes: draughts(3), ..RoomLook::default() },
        RoomLook { atmosphere: atmosphere(1), wind_volumes: draughts(1), ..RoomLook::default() },
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    for (to, volumes, wind) in [(0, 2, 3), (1, 1, 1), (0, 2, 3)] {
        walk.trip(to, settings);
        walk.frame();
        assert_eq!(walk.scene.time_of_day().volumes().len(), volumes, "room {to}'s atmosphere volumes");
        let mut speeds: Vec<f32> =
            walk.scene.wind_candidates().iter().map(|volume| volume.velocity.z).collect();
        speeds.sort_by(f32::total_cmp);
        let expected: Vec<f32> = (0..wind).map(|at| 1.0 + at as f32).collect();
        assert_eq!(speeds, expected, "room {to}'s wind volumes");
    }
    assert!(walk.scene.close_zone(&mut walk.content).is_some(), "a zone was open");
    assert_eq!(walk.scene.time_of_day().volumes().len(), 0, "a close takes them");
    assert!(walk.scene.wind_candidates().is_empty(), "and the wind's");
}

/// A trip brings the fog volumes of the zone it arrives in (M6 V2): each frame offers the tier's nearest of them,
/// the nearest first, and the fogged programs took their constants as the zone came, off the frame thread, so none
/// is a first use on its frames and none was built on one; a trip into a zone with none offers none, and a
/// development arm holds a frame under the tier's.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_brings_the_fog_volumes_of_the_zone_it_arrives_in() {
    let settings = small_settings();
    let looks = [RoomLook { fog_volumes: mists(10), ..RoomLook::default() }, RoomLook::default()];
    let packet = |walk: &mut Walk| {
        walk.frame();
        let mut seen = None;
        walk.frame_seeing(|packet| seen = Some(packet.clone()));
        seen.expect("a packet")
    };
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.scene.follow_render_settings(walk.renderer.settings());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let before = walk.renderer.stats().pipelines;
    walk.trip(0, settings);
    let misted = packet(&mut walk);
    assert_eq!(walk.scene.zone_fog_volumes().len(), 10, "the zone's");
    let tier = walk.renderer.settings().fog_volumes.volumes as usize;
    assert_eq!(misted.fog_volumes.len(), tier.min(10), "the tier's nearest");
    assert_eq!(walk.renderer.stats().fog.volumes_offered as usize, misted.fog_volumes.len());
    let after = walk.renderer.stats().pipelines;
    assert_eq!(
        after.first_use_builds, before.first_use_builds,
        "the fog volumes' programs built as the zone came"
    );
    assert_eq!(
        after.frame_thread_builds,
        before.frame_thread_builds,
        "and the take-in built none on the frame thread: {}",
        walk.renderer.first_use_report()
    );
    walk.scene.set_fog_volume_arm(Some(4));
    assert_eq!(packet(&mut walk).fog_volumes.len(), 4.min(tier), "the arm's");
    walk.scene.set_fog_volume_arm(None);
    walk.trip(1, settings);
    assert!(packet(&mut walk).fog_volumes.is_empty(), "a zone with none offers none");
    assert!(walk.scene.zone_fog_volumes().is_empty());
}

/// A stage that asks for no fog volumes (`--no-fog-volumes`, M6 V2) brings none on a trip: the zone's are neither
/// offered nor declared to the trip's warm-up, so no program takes their constants.
#[test]
#[ignore = "needs a GPU"]
fn a_stage_without_fog_volumes_brings_none() {
    let settings = small_settings();
    let looks = [RoomLook { fog_volumes: mists(10), ..RoomLook::default() }, RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.content.without_fog_volumes();
    walk.scene.follow_render_settings(walk.renderer.settings());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.frame();
    let mut seen = None;
    walk.frame_seeing(|packet| seen = Some(packet.fog_volumes.len()));
    assert_eq!(seen, Some(0), "no volume offered");
    assert!(walk.scene.zone_fog_volumes().is_empty(), "nor held");
    assert_eq!(walk.renderer.stats().fog.volumes_drawn, 0);
}

/// A stage that asks for no probe grids (`--no-probe-grid`, M6 B4) brings none on a trip: the zone's grid is
/// neither loaded nor put on the renderer, and the rest of its look comes as it would.
#[test]
#[ignore = "needs a GPU"]
fn a_stage_without_probe_grids_brings_none() {
    let settings = small_settings();
    let looks = [RoomLook { grid: Some(vec![6.0]), day: true, ..RoomLook::default() }, RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.content.without_probe_grids();
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.frame();
    walk.frame();
    assert!(walk.content.probe_hours().is_empty(), "no grid");
    assert!(walk.content.zone_probe_grid().is_none());
    assert!(!walk.renderer.stats().ambient.grid, "nor on the renderer");
    assert_eq!(walk.scene.time_of_day().timeline(), &lookdev::day(), "its day all the same");
    // Nor does what it declares hold the grid's pipelines, for its load, a boot's or a trip's, though the pack
    // holds one.
    let pack = room_pack(0);
    let (server, _) = walk.content.streaming_parts();
    assert!(!server.assets_of_kind(&pack, AssetKind::ProbeGrid).is_empty(), "the pack holds a grid");
    let zone = walk.scene.zone.as_ref().expect("on stage").streamer.zone();
    let read = walk.content.read(zone).expect("resident");
    let draws = walk.content.zone_draws(&pack, read, WeatherReach::default());
    assert!(!draws.probe_grid, "the declaration leaves the grid out");
}

/// Light rigs that read as a library's by their type, as a cook checks them, but name one preset twice.
const TWICE_NAMED_RIGS: &str = r#"(
    type: "sapphire::world::LightRigLibrary",
    version: 1,
    data: (rigs: [(name: "gameplay", rig: ()), (name: "gameplay", rig: ())]),
)"#;

/// A zone whose look doesn't read (Z3 review F4) can't come, as one whose look's assets don't load can't:
/// the trip into it fails, and the content and the stage both keep the look of the zone on stage, its probe
/// grid on the renderer and its day.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_whose_look_does_not_read_cannot_come() {
    let settings = small_settings();
    let looks = [
        RoomLook { grid: Some(vec![6.0]), day: true, ..RoomLook::default() },
        RoomLook { grid: Some(vec![12.0, 18.0]), rigs: Some(TWICE_NAMED_RIGS), ..RoomLook::default() },
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.frame();
    let rigs = walk.scene.ecs.world().resource::<LightRigs>().0.clone();
    walk.scene.prefetch_zone(room(1), settings);
    walk.scene.hurry_zone(room(1).zone);
    let mut frames = 0;
    while walk.scene.zone_load(room(1).zone) == ZoneLoad::Waiting {
        walk.frame();
        frames += 1;
        assert!(frames < 100_000, "it never said");
        std::thread::sleep(Duration::from_micros(100));
    }
    let load = walk.scene.zone_load(room(1).zone);
    assert!(
        matches!(&load, ZoneLoad::Failed(error) if error.contains("light rigs") && error.contains("twice")),
        "{load:?}"
    );
    assert!(!walk.content.prewarms_pack(&room_pack(1)));
    assert!(walk.scene.arrive_in_zone(room(1).zone, &mut walk.content).is_none());
    walk.frame();
    walk.frame();
    assert_eq!(walk.content.probe_hours(), [6.0], "the grid on stage stays");
    assert_eq!(walk.scene.time_of_day().timeline(), &lookdev::day(), "and the day with it");
    assert_eq!(&walk.scene.ecs.world().resource::<LightRigs>().0, &rigs, "and the rigs");
}

#[test]
#[ignore = "needs a GPU"]
fn a_prefetched_zone_rechecks_its_look_before_arrival_after_a_recook() {
    let settings = small_settings();
    for bad in [false, true] {
        let looks = [
            RoomLook { grid: Some(vec![6.0]), ..RoomLook::default() },
            RoomLook { weather: Some(ZoneWeather { wetness: 0.25, puddles: 0.0 }), ..RoomLook::default() },
        ];
        let source = Arc::new(MemoryPackSource::new());
        let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &looks, no_limits());
        walk.trip(0, settings);
        let target = room(1);
        let zone = target.zone;
        walk.scene.select_zone(target.clone(), settings, &mut walk.content);
        let wait = |walk: &mut Walk| {
            for _ in 0..10_000 {
                if walk.scene.zone_load(zone) != ZoneLoad::Waiting {
                    return;
                }
                walk.frame();
                std::thread::sleep(Duration::from_micros(100));
            }
            panic!("the zone never finished");
        };
        wait(&mut walk);
        assert_eq!(walk.scene.zone_load(zone), ZoneLoad::Ready);
        let handle = walk.content.streaming_parts().0.load::<Zone>(zone).expect("held");
        let before = walk.content.version_of(&handle);
        let edit = RoomLook {
            weather: Some(ZoneWeather { wetness: 0.75, puddles: 0.0 }),
            rigs: bad.then_some(TWICE_NAMED_RIGS),
            sky: true,
            day: true,
            ..RoomLook::default()
        };
        source.insert(&target.pack, dressed_room(SMALL, 1, 2, &edit));
        walk.content.remount(&target.pack).expect("recooked");
        for _ in 0..10_000 {
            walk.content.update(&mut walk.renderer, &walk.gpu);
            if walk.content.version_of(&handle) != before {
                break;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        assert_ne!(walk.content.version_of(&handle), before);
        assert!(walk.scene.arrive_in_zone(zone, &mut walk.content).is_none());
        assert_eq!(walk.scene.zone_load(zone), ZoneLoad::Waiting);
        wait(&mut walk);
        if bad {
            assert!(
                matches!(walk.scene.zone_load(zone), ZoneLoad::Failed(error) if error.contains("light rigs"))
            );
            assert_eq!(walk.scene.zone_on_stage(), Some(room(0).zone));
            assert_eq!(walk.content.probe_hours(), [6.0]);
        } else {
            walk.scene.arrive_in_zone(zone, &mut walk.content).expect("new look");
            walk.frame_seeing(|packet| assert_eq!(packet.weather.wetness, 0.75));
            assert_eq!(walk.scene.time_of_day().timeline(), &lookdev::day());
            assert!(walk.content.zone_sky_material().is_some());
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_late_terrain_failure_releases_the_destination_grid() {
    let looks = [RoomLook { grid: Some(vec![6.0]), terrain: true, bad_tile: true, ..RoomLook::default() }];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    let Walk { scene, content, renderer, gpu, .. } = &mut walk;
    content.streaming_parts().0.mount_now(&room_pack(0)).unwrap();
    let grid = RoomLook::grid_id(0);
    drop(content.hold::<ProbeGrid>(grid, renderer, gpu).unwrap());
    scene.prefetch_zone(room(0), small_settings());
    scene.hurry_zone(room(0).zone);
    for _ in 0..10_000 {
        walk.frame();
        if matches!(walk.scene.zone_load(room(0).zone), ZoneLoad::Failed(_)) {
            break;
        }
        std::thread::sleep(Duration::from_micros(100));
    }
    assert!(
        matches!(walk.scene.zone_load(room(0).zone), ZoneLoad::Failed(error) if error.contains("terrain"))
    );
    assert!(!walk.content.prewarms_pack(&room_pack(0)));
    assert!(walk.content.streaming_parts().0.unload(grid));
}

/// A save of a zone's own day or rigs reaches the stage as the zone recooks (Z3 review F5): the zone on stage, at a
/// new version, brings its look again. Here the recook leaves its day out, which gives the stage's own back, and
/// names rigs of its own.
#[test]
#[ignore = "needs a GPU"]
fn a_recooked_zone_on_stage_brings_its_look_again() {
    let settings = small_settings();
    let looks = [RoomLook { grid: Some(vec![6.0]), day: true, ..RoomLook::default() }];
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &looks, no_limits());
    let stage_day = walk.scene.time_of_day().timeline().clone();
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.frame();
    assert_eq!(walk.scene.time_of_day().timeline(), &lookdev::day(), "the zone's day");
    assert_ne!(&walk.scene.ecs.world().resource::<LightRigs>().0, &lookdev::light_rigs());

    let recooked = RoomLook { day: false, rigs: Some(LOOKDEV_RIGS), ..looks[0].clone() };
    source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, &recooked));
    walk.content.remount(&room_pack(0)).expect("the new pack");
    let mut frames = 0;
    while walk.scene.ecs.world().resource::<LightRigs>().0 != lookdev::light_rigs() {
        walk.frame();
        frames += 1;
        assert!(frames < 10_000, "the recooked zone's look never came");
        std::thread::sleep(Duration::from_micros(100));
    }
    assert_eq!(walk.scene.time_of_day().timeline(), &stage_day, "a day left out gives the stage's back");
}

/// What of a zone's look and ground the stage has: its probe grid, sky material, reflection probes, terrain, footsteps'
/// layers and plants.
fn on_stage(walk: &Walk) -> [bool; 6] {
    [
        walk.renderer.stats().ambient.grid,
        walk.content.zone_sky_material().is_some(),
        !walk.content.reflection_hours().is_empty(),
        walk.renderer.has_terrain(),
        walk.scene.ground_layers().is_some(),
        walk.renderer.stats().foliage_field.plants > 0,
    ]
}

/// Remounts room 0 as `look` cooks it, and draws until `landed`.
fn recook(walk: &mut Walk, source: &MemoryPackSource, look: &RoomLook, landed: impl Fn(&Walk) -> bool) {
    source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, look));
    walk.content.remount(&room_pack(0)).expect("the new pack");
    for _ in 0..5_000 {
        walk.frame();
        if landed(walk) {
            return;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    panic!("the recook never landed: {:?}", on_stage(walk));
}

/// A recook that names a probe grid, sky material, reflection probes, terrain or foliage the zone on stage named none
/// of brings each, one that names them no more takes each off, and those in no pack, and foliage that doesn't read,
/// come with a later pack that holds them whole, the zone itself as it was. Nothing builds a pipeline on the frame's
/// thread.
#[test]
#[ignore = "needs a GPU"]
fn a_recooked_zone_on_stage_has_what_it_names_now() {
    let bare = RoomLook::default();
    let full = RoomLook {
        grid: Some(vec![6.0]),
        sky: true,
        reflections: Some(1),
        terrain: true,
        foliage: true,
        ..RoomLook::default()
    };
    let lost = RoomLook { lost_names: true, ..full.clone() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&bare), no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, small_settings());
    walk.settle();
    walk.frame();
    assert_eq!(on_stage(&walk), [false; 6]);
    let built = walk.renderer.stats().pipelines.frame_thread_builds;
    recook(&mut walk, &source, &full, |walk| on_stage(walk) == [true; 6]);
    recook(&mut walk, &source, &bare, |walk| on_stage(walk) == [false; 6]);
    recook(&mut walk, &source, &lost, |walk| on_stage(walk)[5]);
    for _ in 0..20 {
        walk.frame();
    }
    assert_eq!(on_stage(&walk), [false, false, false, false, false, true], "the rest is in no pack");
    recook(&mut walk, &source, &bare, |walk| on_stage(walk) == [false; 6]);
    let broken = RoomLook { bad_foliage: true, ..full.clone() };
    recook(&mut walk, &source, &broken, |walk| on_stage(walk) == [true, true, true, true, true, false]);
    for _ in 0..20 {
        walk.frame();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!on_stage(&walk)[5], "its foliage doesn't read");
    recook(&mut walk, &source, &full, |walk| on_stage(walk) == [true; 6]);
    assert_eq!(
        walk.renderer.stats().pipelines.frame_thread_builds,
        built,
        "{:?}",
        walk.renderer.first_use_report()
    );
    walk.settle();
    walk.field_follows_its_cells(0);
}

/// A recooked terrain's footsteps read its own layers, built again off the frame.
#[test]
#[ignore = "needs a GPU"]
fn a_recooked_terrain_brings_the_layers_its_footsteps_read() {
    let look = RoomLook { terrain: true, ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&look), no_limits());
    walk.trip(0, small_settings());
    walk.settle();
    let under = |walk: &Walk| walk.scene.ground_layers().and_then(|layers| layers.layer_at(4.0, 4.0));
    assert_eq!(under(&walk), Some(0), "the meadow");
    let rock = RoomLook { rock: true, ..look };
    recook(&mut walk, &source, &rock, |walk| under(walk) == Some(1));
}

/// Raises the first sample of room 0's one cell of terrain to its height range's top, a metre, as a brush's push does.
fn push_a_spike(walk: &mut Walk) {
    use sapphire_livelink::protocol::{TerrainEdit, TileWrite, TileWrites};

    let side = SMALL.cell_size as u32 + 1;
    let heights = sapphire_zone::terrain::tile::channel_offsets(side)[2] as u32;
    let write = TileWrite { at: heights, bytes: u16::MAX.to_le_bytes().to_vec() };
    let tiles = vec![TileWrites { cell: [0, 0], writes: vec![write] }];
    let edit = TerrainEdit { zone: room(0).zone, side, tiles };
    walk.content.edit_terrain(&edit, &mut walk.renderer).expect("laid");
}

/// The first sample of room 0's terrain as it's drawn, and its height where a pushed cell holds it.
fn spike(walk: &Walk) -> (u16, Option<Option<f32>>) {
    let drawn = walk.renderer.terrain_tile([0, 0]).expect("its one cell").heights[0];
    (drawn, walk.content.pushed_ground().and_then(|pushed| pushed.height_at(0.0, 0.0)))
}

/// Ground a brush pushed is the cook's again once a cook has it too and a later one changes it: its grass, footsteps
/// and fights stand on what's drawn.
#[test]
#[ignore = "needs a GPU"]
fn a_later_cook_replaces_the_ground_a_brush_pushed() {
    let look = RoomLook { terrain: true, ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&look), no_limits());
    walk.trip(0, small_settings());
    walk.settle();
    push_a_spike(&mut walk);
    let tile = walk.content.streaming_parts().0.load::<TerrainTile>(RoomLook::terrain_ids(0).1);
    let tile = tile.expect("held");
    let version = walk.content.version_of(&tile);
    let caught_up = RoomLook { spike: true, ..look.clone() };
    recook(&mut walk, &source, &caught_up, |walk| walk.content.version_of(&tile) > version);
    walk.frame();
    assert_eq!(spike(&walk), (u16::MAX, Some(Some(1.0))), "the cook has it too");
    recook(&mut walk, &source, &look, |walk| spike(walk) == (0, None));
}

/// A recook that lays the zone's terrain anew, here naming no layer's kind and then naming one again, keeps what a
/// brush pushed onto it.
#[test]
#[ignore = "needs a GPU"]
fn a_terrain_laid_anew_keeps_what_a_brush_pushed() {
    let look = RoomLook { terrain: true, ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&look), no_limits());
    walk.trip(0, small_settings());
    walk.settle();
    push_a_spike(&mut walk);
    for one_kind in [true, false] {
        let recooked = RoomLook { one_kind, ..look.clone() };
        recook(&mut walk, &source, &recooked, |walk| walk.scene.ground_layers().is_none() == one_kind);
        walk.frame();
        assert_eq!(spike(&walk), (u16::MAX, Some(Some(1.0))), "one kind: {one_kind}");
    }
}

/// Reflection probes the renderer wouldn't show go on with the next good cook of them, and nothing waits meanwhile.
#[test]
#[ignore = "needs a GPU"]
fn reflection_probes_the_renderer_refused_come_with_the_next_cook() {
    let look = |count| RoomLook { reflections: Some(count), ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &[look(1)], no_limits());
    walk.trip(0, small_settings());
    walk.settle();
    walk.content.lose_shown_reflections(&mut walk.renderer);
    walk.frame();
    assert!(walk.content.reflection_hours().is_empty(), "refused");
    assert!(walk.content.reflections_whole(), "nothing to wait for");
    // Another set takes the slot lost, so the next cook's is its own.
    let other = RoomLook::reflection_probes(1).to_cooked().expect("it cooks");
    let other = ReflectionProbes::read(&other).expect("it reads");
    walk.renderer.upload_reflection_probes(other).expect("room for it");
    recook(&mut walk, &source, &look(2), |walk| !walk.content.reflection_hours().is_empty());
}

/// Reflection probes the renderer refused are tried again as their zone is opened again: it may have been short of
/// memory.
#[test]
#[ignore = "needs a GPU"]
fn reflection_probes_the_renderer_refused_are_tried_again_as_their_zone_opens() {
    let look = RoomLook { reflections: Some(1), ..RoomLook::default() };
    let mut walk = Walk::dressed_rooms(SMALL, &[look], no_limits());
    walk.trip(0, small_settings());
    walk.settle();
    walk.content.refuse_shown_reflections(&mut walk.renderer);
    walk.frame();
    assert!(walk.content.reflection_hours().is_empty(), "not again while the zone stands");
    let zone = SyntheticZone::room_id(0);
    walk.content.begin_zone(zone, &room_pack(0), &mut walk.renderer, &walk.gpu).expect("it opens");
    assert!(!walk.content.reflection_hours().is_empty(), "tried again");
}

/// A zone whose reflection probes were in no pack as it arrived has them once a later pack holds them.
#[test]
#[ignore = "needs a GPU"]
fn reflection_probes_in_no_pack_come_with_a_later_one() {
    let look = RoomLook { reflections: Some(1), lost_names: true, ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&look), no_limits());
    walk.trip(0, small_settings());
    walk.settle();
    assert!(walk.content.reflection_hours().is_empty(), "no pack holds them");
    let whole = RoomLook { lost_names: false, ..look };
    recook(&mut walk, &source, &whole, |walk| !walk.content.reflection_hours().is_empty());
}

/// A recook under a trip's wipe whose plant doesn't read holds the wipe no longer than it takes to fail.
#[test]
#[ignore = "needs a GPU"]
fn a_wipe_lifts_on_a_zone_whose_recooked_plants_failed() {
    let look = RoomLook { foliage: true, tree_alone: true, ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&look), no_limits());
    walk.trip(0, small_settings());
    let bad = RoomLook { tree_alone: false, bad_grass: true, ..look };
    recook(&mut walk, &source, &bad, |walk| {
        let field = walk.renderer.stats().foliage_field;
        field.kinds == 0
    });
    for _ in 0..200 {
        walk.frame();
        std::thread::sleep(Duration::from_micros(200));
    }
    assert_eq!(walk.renderer.stats().foliage_field.kinds, 0, "its grass didn't load");
    assert!(walk.scene.zone_arrived(&walk.content), "nothing more is coming");
}

/// A tree whose impostor atlas is in no pack, or doesn't read, stands without it, and draws with it once a later pack
/// holds it whole, its plants standing meanwhile.
#[test]
#[ignore = "needs a GPU"]
fn an_impostor_atlas_in_no_pack_or_broken_comes_with_a_later_one() {
    for lost_atlas in [true, false] {
        let look = RoomLook { foliage: true, lost_atlas, bad_atlas: !lost_atlas, ..RoomLook::default() };
        let source = Arc::new(MemoryPackSource::new());
        let mut walk =
            Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&look), no_limits());
        walk.look_from(Vec3::new(16.0, 0.0, 16.0));
        walk.trip(0, small_settings());
        walk.settle();
        walk.frame();
        let without = walk.renderer.stats().foliage_field;
        assert!(without.kinds == 2 && without.plants > 0 && without.atlas_bytes == 0, "{without:?}");
        let whole = RoomLook { lost_atlas: false, bad_atlas: false, ..look };
        let stood = std::cell::Cell::new(true);
        recook(&mut walk, &source, &whole, |walk| {
            let field = walk.renderer.stats().foliage_field;
            stood.set(stood.get() && field.plants == without.plants);
            field.atlas_bytes > 0
        });
        assert!(stood.get(), "its plants never left");
    }
}

/// An impostor atlas in no pack as a trip asked for it, in one mounted before the zone arrives, is drawn with too.
#[test]
#[ignore = "needs a GPU"]
fn an_impostor_atlas_mounted_under_a_trip_is_drawn_with() {
    let look = RoomLook { foliage: true, lost_atlas: true, ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&look), no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.scene.prefetch_zone(room(0), small_settings());
    for _ in 0..5_000 {
        if walk.scene.zone_load(room(0).zone) == ZoneLoad::Ready {
            break;
        }
        walk.frame();
        std::thread::sleep(Duration::from_micros(200));
    }
    assert_eq!(walk.scene.zone_load(room(0).zone), ZoneLoad::Ready);
    let atlas = SyntheticZone::room_foliage_id(0);
    let atlas = sapphire_zone::foliage::ImpostorAtlas::of(atlas, "tree").albedo;
    let (mut plants, _) = SMALL.room_foliage(0);
    plants.retain(|asset| asset.id == atlas);
    source.insert("atlases", write_pack(plants).expect("a pack"));
    walk.content.streaming_parts().0.mount_now("atlases").expect("mounted");
    walk.trip(0, small_settings());
    for _ in 0..5_000 {
        if walk.renderer.stats().foliage_field.atlas_bytes > 0 {
            break;
        }
        walk.frame();
        std::thread::sleep(Duration::from_micros(200));
    }
    let field = walk.renderer.stats().foliage_field;
    assert!(field.plants > 0 && field.atlas_bytes > 0, "{field:?}");
}

/// A plant's mesh in no pack is warned of once a pack change, however many frames its trees' atlases take to come.
#[test]
#[ignore = "needs a GPU"]
fn a_plant_in_no_pack_is_warned_of_once_a_cook() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use tracing::span::{Attributes, Id, Record};

    #[derive(Clone, Default)]
    struct Warnings(Arc<AtomicU32>);
    impl tracing::field::Visit for Warnings {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            let asked =
                field.name() == "message" && format!("{value:?}").contains("meshes can't be asked for");
            self.0.fetch_add(u32::from(asked), Ordering::Relaxed);
        }
    }
    impl tracing::Subscriber for Warnings {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() == tracing::Level::WARN
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            event.record(&mut self.clone());
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    let look = RoomLook { foliage: true, tree_alone: true, lost_atlas: true, ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    source.insert(BASE_PACK, write_pack(vec![character()]).expect("a pack"));
    source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, &look));
    let mut walk = Walk::standing(SlowReads(source.clone()), BASE_PACK, no_limits(), None);
    walk.trip(0, small_settings());
    walk.settle();
    let log = Warnings::default();
    tracing::subscriber::with_default(log.clone(), || {
        let lost = RoomLook { tree_alone: false, lost_atlas: false, lost_grass: true, ..look };
        recook(&mut walk, &source, &lost, |walk| walk.renderer.stats().foliage_field.kinds == 0);
        for _ in 0..200 {
            walk.frame();
            std::thread::sleep(Duration::from_micros(200));
        }
    });
    assert_eq!(log.0.load(Ordering::Relaxed), 1);
}

/// A recooked probe grid the renderer refuses leaves the one before it lighting the zone, as any reload that fails
/// keeps the last version, and a good cook after it goes on. One refused as its zone arrives is replaced by a good
/// cook too.
#[test]
#[ignore = "needs a GPU"]
fn a_probe_grid_the_renderer_refuses_gives_way_to_the_last_good_one() {
    let look = |hour: f32, grid_too_large| RoomLook {
        grid: Some(vec![hour]),
        grid_too_large,
        ..RoomLook::default()
    };
    let lit = |walk: &Walk| (walk.renderer.stats().ambient.grid, walk.content.probe_hours().to_vec());
    for refused_first in [false, true] {
        let source = Arc::new(MemoryPackSource::new());
        let first = [look(6.0, refused_first)];
        let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &first, no_limits());
        walk.trip(0, small_settings());
        walk.frame();
        assert_eq!(lit(&walk), if refused_first { (false, vec![]) } else { (true, vec![6.0]) });
        let recook = |walk: &mut Walk, look: &RoomLook, landed: &dyn Fn(&Walk) -> bool| {
            source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, look));
            walk.content.remount(&room_pack(0)).expect("the new pack");
            for _ in 0..10_000 {
                walk.frame();
                if landed(walk) {
                    return;
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            panic!("it never landed: {:?}", lit(walk));
        };
        if !refused_first {
            recook(&mut walk, &look(9.0, true), &|walk| walk.content.stats().reload_failures == 1);
            assert_eq!(lit(&walk), (true, vec![6.0]), "the last good grid lights the zone");
        }
        recook(&mut walk, &look(12.0, false), &|walk| lit(walk) == (true, vec![12.0]));
    }
}

/// Exit test 2: a zone coming parses its day and rigs on a job, so a trip into one that names both builds nothing
/// on the frame's thread, and brings its look all the same.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_coming_reads_its_look_off_the_frames_thread() {
    use sapphire_core::frame_loads::{self, InPlay};

    let settings = small_settings();
    let looks = [
        RoomLook { grid: Some(vec![6.0]), ..RoomLook::default() },
        RoomLook { grid: Some(vec![12.0]), day: true, rigs: Some(LOOKDEV_RIGS), ..RoomLook::default() },
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    let start = frame_loads::loads();
    let in_play = InPlay::begin();
    walk.trip(1, settings);
    walk.frame();
    drop(in_play);
    let loads = frame_loads::loads();
    assert_eq!((loads.decodes, loads.builds), (start.decodes, start.builds), "{start:?} to {loads:?}");
    assert_eq!(walk.scene.time_of_day().timeline(), &lookdev::day(), "the zone's day");
    assert_eq!(&walk.scene.ecs.world().resource::<LightRigs>().0, &lookdev::light_rigs(), "and its rigs");
}

/// Exit test 2 on a trip (M5 Z2): a zone coming with a mesh whose copy is kept (an ambient cast's, which it keeps
/// as its section comes) brings the copy built off the frame's thread, with its decode, and the copy is what the
/// mesh's bytes make.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_coming_copies_a_kept_mesh_off_the_frames_thread() {
    use sapphire_core::frame_loads::{self, InPlay};

    let settings = small_settings();
    let mut walk = Walk::rooms(SMALL, 2, no_limits(), Vec::new());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    let kept = SyntheticZone::room_instance_mesh(1);
    walk.content.keep_mesh_copy(kept);
    let start = frame_loads::loads();
    let in_play = InPlay::begin();
    walk.trip(1, settings);
    walk.frame();
    drop(in_play);
    let loads = frame_loads::loads();
    assert_eq!((loads.decodes, loads.builds), (start.decodes, start.builds), "{start:?} to {loads:?}");
    let copy = walk.content.mesh_copy(kept).expect("the kept copy");
    let mut bytes = sapphire_assets::material::AlignedVec::<16>::new();
    bytes.extend_from_slice(&SyntheticZone::instance_patch_bytes(1));
    assert_eq!(copy, &Mesh::read(&bytes).expect("a mesh").to_mesh().expect("its copy"), "the same mesh");
}

/// M6 V8a: a trip between two zones without a field of their own (the synthetic rooms place entities alone, so no
/// field's kinds are set on the way) starts grass's interaction buffer over, deep snow's press with it: the first
/// frame after the arrival sets every texel at rest, so the next zone never shows the last one's trenches. No frame
/// before it, the coming zone's among them, starts it over. The rooms draw no grass, so the trail itself isn't
/// drawn here; the same reset starts both (`GrassTrail::reset`), and the renderer's GPU tests show the press's.
/// The press is the stage's while it may lay a cover (a tool's snow here, the rooms' plans laying none): without
/// it, the press's textures go and it draws nothing, though its pipeline stays built.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_between_zones_without_a_field_starts_the_interaction_buffer_over() {
    let settings = small_settings();
    let mut walk = Walk::rooms(SMALL, 2, no_limits(), Vec::new());
    // The press, as a zone whose weather may lay a cover makes it.
    let inventory = PipelineInventory { cover_surfaces: true, ..PipelineInventory::default() };
    walk.renderer.prewarm(&inventory);
    let snow = Weather { snow: 0.8, ..Weather::DRY };
    walk.scene.set_weather(Some(snow));
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.frame();
    let starts = |walk: &Walk| {
        let trail = walk.renderer.stats().grass_trail;
        (trail.press.bytes > 0, trail.press.refills, trail.press.started)
    };
    // The character standing in the room presses it each frame: the whole square refilled, every press tier's since
    // the rectangle's kill line (line 78). Under the rectangle's arm (M6 V8d) its frames refill no texel, since it
    // presses nothing inside the press's square, and the arrival's takes the whole square.
    assert_eq!(starts(&walk), (true, 1, 0), "{:?}", walk.renderer.stats().grass_trail);
    // To the next room, frame by frame as `Walk::trip` goes, to read the first frame after the arrival.
    walk.scene.prefetch_zone(room(1), settings);
    walk.scene.hurry_zone(room(1).zone);
    let mut frames = 0;
    while walk.scene.zone_load(room(1).zone) != ZoneLoad::Ready {
        walk.frame();
        assert_eq!(starts(&walk), (true, 1, 0), "the coming zone starts nothing over");
        frames += 1;
        assert!(frames < 100_000, "it never came");
        std::thread::sleep(Duration::from_micros(100));
    }
    walk.scene.arrive_in_zone(room(1).zone, &mut walk.content).expect("it's ready");
    walk.frame();
    let arrived = walk.renderer.stats().grass_trail;
    assert_eq!(starts(&walk), (true, 1, 1), "{arrived:?}");
    assert_eq!(arrived.press.texels, 512 * 512, "{:?}", arrived.press);
    assert_eq!(arrived.press.texels_brought_in, 512 * 512, "{:?}", arrived.press);
    walk.frame();
    assert_eq!(starts(&walk), (true, 1, 0), "once");
    // No cover the stage may lay, no press: its textures go, and its pipeline stays.
    walk.scene.set_weather(None);
    walk.frame();
    walk.frame();
    let gone = walk.renderer.stats().grass_trail.press;
    assert_eq!((gone.bytes, gone.refills, gone.pipelines), (0, 0, 1), "{gone:?}");
}

/// A run started over in the zone it stands in starts the interaction buffer over as a trip does: the new run's first
/// frame sets every texel at rest, so it shows none of the last run's trenches or cut grass, and the next goes on
/// from it. A frame without a view in between, as a window whose surface gives no image prepares, doesn't lose it.
#[test]
#[ignore = "needs a GPU"]
fn a_run_started_over_starts_the_interaction_buffer_over() {
    let settings = small_settings();
    let mut walk = Walk::rooms(SMALL, 2, no_limits(), Vec::new());
    let inventory = PipelineInventory { cover_surfaces: true, ..PipelineInventory::default() };
    walk.renderer.prewarm(&inventory);
    walk.scene.set_weather(Some(Weather { snow: 0.8, ..Weather::DRY }));
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.frame();
    let starts = |walk: &Walk| {
        let press = walk.renderer.stats().grass_trail.press;
        (press.refills, press.started, press.texels_brought_in)
    };
    assert_eq!(starts(&walk), (1, 0, 0), "{:?}", walk.renderer.stats().grass_trail);
    for skipped in [false, true] {
        walk.scene.start_run_over();
        if skipped {
            let packet = walk.scene.frame_packet(1.0, None, &mut ());
            walk.renderer.prepare(&walk.gpu, packet);
            walk.renderer.finish_skipped_frame(&walk.gpu);
            walk.scene.end_frame();
        }
        walk.frame();
        assert_eq!(starts(&walk), (1, 1, 512 * 512), "the new run's first frame, one skipped: {skipped}");
        walk.frame();
        assert_eq!(starts(&walk), (1, 0, 0), "once, one skipped: {skipped}");
    }
}

/// A memory warning between a trip's exit and its swap (M6 X2): on iOS the game trims on the frame's thread
/// between frames, whatever is under way, so a trip's zone may be coming as it does. Trimmed every frame of the
/// zone's coming and once more when it's ready, the trip still swaps, and it ends holding what a trip without
/// the warnings holds, having read no more: what the stage and the coming zone hold isn't unloaded, so
/// nothing they hold is read twice.
#[test]
#[ignore = "needs a GPU"]
fn a_memory_warning_between_a_trips_exit_and_its_swap_reads_nothing_held_again() {
    let settings = small_settings();
    let trip = |warn: bool| {
        let mut walk = Walk::rooms(SMALL, 2, no_limits(), Vec::new());
        walk.look_from(Vec3::new(16.0, 0.0, 16.0));
        walk.trip(0, settings);
        walk.holds();
        walk.scene.prefetch_zone(room(1), settings);
        walk.scene.hurry_zone(room(1).zone);
        let mut warnings = 0;
        for frames in 0.. {
            let ready = walk.scene.zone_load(room(1).zone) == ZoneLoad::Ready;
            if warn {
                walk.content.memory_warning(Os::Ios).expect("iOS trims");
                warnings += 1;
            }
            if ready {
                break;
            }
            assert_eq!(walk.scene.zone_load(room(1).zone), ZoneLoad::Waiting);
            assert!(frames < 100_000, "it never came");
            walk.frame();
            std::thread::sleep(Duration::from_micros(100));
        }
        // The swap, as `trip` does it from a zone that's ready.
        walk.trip(1, settings);
        let held = walk.holds();
        (held, walk.content.stats().admitted_total, warnings)
    };
    let (quiet, quiet_read, _) = trip(false);
    let (warned, warned_read, warnings) = trip(true);
    assert!(warnings >= 1, "a warning before the swap");
    assert_eq!(warned, quiet, "the same place held");
    assert_eq!(warned_read, quiet_read, "nothing read again");
}

/// A pack that isn't there says so, and what's on stage stays. Asking again tries again.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_that_cannot_come_leaves_what_is_on_stage() {
    let settings = small_settings();
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &[RoomLook::default()], no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    let held = walk.holds();

    let nowhere = room(1);
    walk.scene.prefetch_zone(nowhere.clone(), settings);
    walk.scene.hurry_zone(nowhere.zone);
    let mut frames = 0;
    while !matches!(walk.scene.zone_load(nowhere.zone), ZoneLoad::Failed(_)) {
        walk.frame();
        frames += 1;
        assert!(frames < 100_000, "it never said");
        std::thread::sleep(Duration::from_micros(100));
    }
    assert!(walk.scene.arrive_in_zone(nowhere.zone, &mut walk.content).is_none());
    assert!(walk.scene.zone_settled(), "the zone on stage stays");
    assert_eq!(walk.holds(), held);
    source.insert(&nowhere.pack, dressed_room(SMALL, 1, 2, &RoomLook::default()));
    for _ in 0..3 {
        walk.frame();
        assert!(matches!(walk.scene.zone_load(nowhere.zone), ZoneLoad::Failed(_)));
    }
    walk.scene.prefetch_zone(nowhere.clone(), settings);
    assert_eq!(walk.scene.zone_load(nowhere.zone), ZoneLoad::Waiting, "trying again");
    walk.trip(1, settings);
    assert!(walk.scene.zone_settled());
}

/// A hub stays within streaming's budgets: past nine tenths of the room meshes have, a zone coming next
/// waits, unless someone's waiting for it.
#[test]
#[ignore = "needs a GPU"]
fn a_full_server_makes_a_prefetch_wait_until_someone_is_waiting_for_it() {
    let settings = small_settings();
    let mut budgets = no_limits();
    let mut walk = {
        // As much room as the first room's meshes need, and no more.
        let mut probe = Walk::rooms(SMALL, 2, no_limits(), Vec::new());
        probe.look_from(Vec3::new(16.0, 0.0, 16.0));
        probe.trip(0, settings);
        probe.holds();
        let (server, _) = probe.content.streaming_parts();
        budgets.resident[AssetKind::Mesh.index()] = server.stats().resident[AssetKind::Mesh.index()];
        Walk::rooms(SMALL, 2, budgets, Vec::new())
    };
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.holds();
    let target = room(1);
    walk.scene.prefetch_zone(target.clone(), settings);
    for _ in 0..200 {
        walk.frame();
        std::thread::sleep(Duration::from_micros(100));
    }
    assert_eq!(walk.scene.zone_load(target.zone), ZoneLoad::Waiting);
    walk.trip(1, settings);
    assert_eq!(walk.scene.stream_stats().expect("a zone is open").failed, 0);
}

/// A hub's next zone warms its pipelines up off the frame (M4 H1), and asks for no mesh until they're taken
/// in: no frame builds one or waits for one.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_coming_next_warms_up_off_the_frame() {
    let settings = small_settings();
    let flags = [
        MaterialFlags::empty(),
        MaterialFlags::DOUBLE_SIDED,
        MaterialFlags::ALPHA_TEST,
        MaterialFlags::DOUBLE_SIDED | MaterialFlags::ALPHA_TEST,
    ];
    let keys: Vec<PipelineKey> = flags
        .iter()
        .map(|&flags| PipelineKey {
            family: MaterialFamily::Environment,
            flags,
            format: PositionFormat::Float32,
            reflection: false,
        })
        .collect();
    let mut walk = Walk::rooms(SMALL, 1, no_limits(), keys);
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    // The character's own, on its first frames.
    for _ in 0..3 {
        walk.frame();
    }
    let before = walk.renderer.stats().pipelines;
    assert_eq!(before.hitches(), 0, "{}", walk.renderer.first_use_report());
    walk.scene.prefetch_zone(room(0), settings);
    let mut frames = 0;
    while walk.scene.zone_load(room(0).zone) != ZoneLoad::Ready {
        walk.frame();
        frames += 1;
        assert!(frames < 100_000, "it never came");
        std::thread::sleep(Duration::from_micros(100));
    }
    let warmed = walk.renderer.stats().pipelines;
    assert!(warmed.prewarmed > before.prewarmed, "its keys were built");
    assert_eq!(
        warmed.warmed_off_frame - before.warmed_off_frame,
        warmed.prewarmed - before.prewarmed,
        "each on the warm-up's threads"
    );
    assert_eq!(walk.renderer.stats().warm_up.answered, walk.renderer.stats().warm_up.requests);
    walk.trip(0, settings);
    walk.settle();
    let stats = walk.renderer.stats().pipelines;
    assert_eq!(
        stats.first_use_builds, before.first_use_builds,
        "nothing came before its pipelines: {stats:?}"
    );
    // The trip's own arrival may wait on a load screen (`Content::open_zone`), but builds nothing on a frame.
    assert_eq!(stats.frame_thread_builds, 0, "{}", walk.renderer.first_use_report());
}

/// Trip after trip between two zones, a hub and a room, each with a probe grid it brings (M5 M6), on each class
/// of device's settings and budgets: after the first round, each visit to a room holds the same as the visit
/// before it, on the server and the renderer, its mesh pool's capacity among it (M5 D9), and no buffer grows.
/// Each room leads back to the other, so the room left stays warm for the trip back: its pack mounted and its
/// cells cached, on the server and on the renderer, counted against the mesh budget and within it, and given
/// back when the cache is let go of. `--nocapture` in release reports it at a size worth reporting; a debug
/// build, as CI's, goes between small ones and holds the same.
#[test]
#[ignore = "needs a GPU"]
fn a_repeated_trip_does_not_grow() {
    let tiers = if cfg!(debug_assertions) {
        let zone = SyntheticZone { texture: 8, ..SMALL };
        vec![
            ("debug, Desktop's budgets", zone, StreamSettings::DESKTOP, AssetBudgets::DESKTOP),
            ("debug, Mobile's budgets", zone, StreamSettings::MOBILE, AssetBudgets::MOBILE),
        ]
    } else {
        let room =
            SyntheticZone { side: 8, cell_size: 64.0, instances: 8, lights: 2, quads: 64, texture: 512 };
        let mobile = SyntheticZone { quads: 32, texture: 256, ..room };
        vec![
            ("Desktop's budgets", room, StreamSettings::DESKTOP, AssetBudgets::DESKTOP),
            ("Mobile's budgets", mobile, StreamSettings::MOBILE, AssetBudgets::MOBILE),
        ]
    };
    // Grids of a size, as the rooms are.
    let looks = [
        RoomLook { grid: Some(vec![6.0, 18.0]), ..RoomLook::default() },
        RoomLook { grid: Some(vec![12.0, 20.0]), ..RoomLook::default() },
    ];
    for (name, zone, settings, budgets) in tiers {
        let mut walk = Walk::dressed_rooms(zone, &looks, budgets);
        walk.look_from(Vec3::new(32.0, 0.0, 32.0));
        walk.trip(0, settings);
        let in_first = walk.holds();
        let one_room = walk.renderer.stats().mesh_pool_capacity;
        println!(
            "{name}: {} cells of {} triangles and a {}px texture, {one_room} B of mesh pool: {in_first:?}",
            zone.side * zone.side,
            2 * zone.quads * zone.quads,
            zone.texture,
        );
        // A hub holds where it is and where it leads at once, so the first round may grow buffers to two rooms'
        // worth; no round after it grows anything.
        let mut after_first: Option<(u64, u32)> = None;
        // What each room held on the round before, from the second on.
        let mut visits: [Option<TripHolds>; 2] = [None, None];
        let mut holds_as_before = |walk: &mut Walk, room: u32, lap: u32, how: &str| {
            let held = walk.holds();
            assert_eq!(walk.content.probe_hours(), looks[room as usize].grid.as_deref().unwrap_or_default());
            if lap > 0 {
                let before = visits[room as usize].get_or_insert(held);
                assert_eq!(held, *before, "{name}, trip {lap}, {how}");
                // From the second round on, every trip leaves the other room.
                let kept = left_warm(walk, 1 - room);
                assert!(kept > 0, "{name}, trip {lap}, {how}: the room left stays warm for the trip back");
            }
        };
        for lap in 0..6 {
            // Warm: the hub says the next is coming, and it's in before the trip.
            walk.scene.prefetch_exits(&mut walk.content, settings);
            for _ in 0..600 {
                walk.frame();
                if walk.scene.zone_load(room(lap % 2).zone) == ZoneLoad::Ready {
                    break;
                }
                std::thread::sleep(Duration::from_micros(500));
            }
            let warm = walk.trip(lap % 2, settings);
            holds_as_before(&mut walk, lap % 2, lap, "warm");
            // Cold: nothing went ahead of it.
            let cold = walk.trip((lap + 1) % 2, settings);
            holds_as_before(&mut walk, (lap + 1) % 2, lap, "cold");
            println!(
                "{name}, round {lap}: warm {:?} over {} frames, cold {:?} over {} frames, worst upload {:?}",
                warm.load, warm.frames, cold.load, cold.frames, cold.worst_upload,
            );
            walk.trip(lap % 2, settings);
            holds_as_before(&mut walk, lap % 2, lap, "back");
            // The room left stays warm, so the pool holds both rooms after the first round and gives nothing back
            // on a trip between them (the give-back, M5 D9, is for a zone that doesn't lead back); it never grows
            // past what it held after that round, and nothing else grows.
            let stats = walk.renderer.stats();
            let now = (stats.mesh_pool_capacity, stats.buffer_growths - stats.mesh_pool.growths);
            match after_first {
                None => {
                    println!("{name}: {} B of mesh pool after the first round", now.0);
                    after_first = Some(now);
                }
                Some((capacity, growths)) => {
                    assert_eq!(now.0, capacity, "{name}, trip {lap}: the pool grew");
                    assert_eq!(now.1, growths, "{name}, trip {lap}: a buffer grew");
                }
            }
        }
        // What stays of the room left is a cache: nothing holds it, so letting the cache go gives it back, from
        // the server and then from the renderer.
        let meshes = walk.renderer.stats().meshes;
        let kept = left_warm(&mut walk, 0);
        walk.content.trim();
        walk.drain();
        assert_eq!(left_warm(&mut walk, 0), 0, "{name}: the room left is a cache, which goes");
        assert!(
            walk.renderer.stats().meshes + kept as u32 <= meshes,
            "{name}: and its meshes leave the renderer"
        );
    }
}

/// How many of room `left`'s meshes the server still holds, which must be within the mesh budget with the rest
/// of what it holds (M5 M6: a room that leads back keeps the one left warm, as a cache under the budget).
fn left_warm(walk: &mut Walk, left: u32) -> usize {
    let (server, _) = walk.content.streaming_parts();
    let meshes = server.assets_of_kind(&room_pack(left), AssetKind::Mesh);
    let kept = meshes.iter().filter(|&&id| server.is_resident(id)).count();
    let stats = server.stats();
    let (held, budget) = (stats.resident[AssetKind::Mesh.index()], stats.budgets.resident(AssetKind::Mesh));
    assert!(held <= budget, "the meshes resident, {held} B, are within their budget, {budget} B");
    kept
}

/// A trip holds one zone's reflection probes at a time (M6 E4): two rooms with probes of their own, each the
/// other's way back, which a hub keeps mounted and coming. A zone coming asks for no probes; the arrival asks for
/// its own, shows them under the wipe made a bound a frame, never read before they're whole, and lets the room
/// left's go though its pack stays: after each trip, out, back and out again, the renderer holds one set, the room
/// arrived in's, its keys' bytes that room's alone, whole by the time the wipe may lift.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_holds_one_zones_reflection_probes() {
    let settings = small_settings();
    let probes = [6, 10];
    let looks = probes.map(|count| RoomLook { reflections: Some(count), ..RoomLook::default() });
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    for (trip, to) in [0, 1, 0, 1].into_iter().enumerate() {
        let left = 1 - to;
        let arrival = walk.trip(to, settings);
        assert!(walk.content.reflections_whole(), "trip {trip}: the wipe waited for its set whole");
        // Made under the wipe the desktop's bound a frame: the 10 over three frames, read as made for two of them;
        // the 6 over two, for one.
        let making = probes[to as usize].div_ceil(4) - 1;
        assert_eq!(
            arrival.probes,
            (4, making),
            "trip {trip}: the most composed in a frame, the frames it was made"
        );
        // The room left's goes with the frees of the next update, and its retirement after.
        walk.drain();
        let ambient = walk.renderer.stats().ambient;
        let one_room = (1, RoomLook::reflection_key_bytes(probes[to as usize]), probes[to as usize]);
        assert_eq!(
            (ambient.probe_sets, ambient.probe_key_bytes, ambient.reflection_probes),
            one_room,
            "trip {trip}: the room arrived in's set alone, shown",
        );
        assert!(!ambient.probes_making, "trip {trip}: and whole");
        if trip > 0 {
            let (server, _) = walk.content.streaming_parts();
            assert!(
                server.is_mounted(&room_pack(left)) && !server.is_resident(RoomLook::reflections_id(left)),
                "trip {trip}: the room left's pack stays, its probes don't"
            );
        }
        // The way back coming, as a hub has it, asks for none of its probes.
        walk.scene.prefetch_exits(&mut walk.content, settings);
        let mut frames = 0;
        while walk.scene.zone_load(room(left).zone) != ZoneLoad::Ready {
            walk.frame();
            frames += 1;
            assert!(frames < 100_000, "it never came");
            std::thread::sleep(Duration::from_micros(100));
        }
        walk.drain();
        let ambient = walk.renderer.stats().ambient;
        assert_eq!(
            (ambient.probe_sets, ambient.probe_key_bytes),
            (one_room.0, one_room.1),
            "trip {trip}: the way back is ready with none of its keys held"
        );
    }
    // Each arrival's set was made over frames, and never read half made.
    assert_eq!(walk.renderer.stats().ambient.frames_read_unmade, 0);
}

/// A trip gives the mesh pool's room back under its wipe (M5 D9): around three rooms, each leading only to the
/// next, so a room left isn't kept coming (as the town isn't, and unlike a hub's way back, M5 M6), and on each
/// arrival the pool comes down to its floor for the room arrived in and the character, the same on each visit to
/// a room, below what it held with the room left in it. Its old buffers and its new are both alive until the fence
/// lets the old go, and never more: the peak is what it held before and its floor after.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_leaves_the_mesh_pool_at_its_floor() {
    let zone = SyntheticZone { side: 4, cell_size: 32.0, instances: 2, lights: 1, quads: 64, texture: 0 };
    let settings = small_settings();
    let mut walk = Walk::rooms(zone, 3, no_limits(), Vec::new());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    let mib = |bytes: u64| bytes as f64 / 1_048_576.0;
    let mut floors: [Option<u64>; 3] = [None; 3];
    for (visit, to) in [0, 1, 2, 0, 1].into_iter().enumerate() {
        let compactions = walk.renderer.stats().mesh_pool.compactions;
        let trip = walk.trip(to, settings);
        let stats = walk.renderer.stats();
        let pool = stats.mesh_pool;
        println!(
            "trip {visit} to room {to}: {:.2} MiB of mesh pool before arriving, {:.2} after over {} frames, {} parts \
             compacted, a peak of {:.2}",
            mib(trip.pool.before),
            mib(stats.mesh_pool_capacity),
            trip.pool.frames,
            pool.compactions - compactions,
            mib(trip.pool.peak),
        );
        assert!(!pool.compacting, "trip {visit}: {pool:?}");
        assert_eq!(stats.mesh_pool_capacity, pool.floor, "trip {visit}: at the floor for what it holds");
        let floor = *floors[to as usize].get_or_insert(pool.floor);
        assert_eq!(pool.floor, floor, "trip {visit}: room {to}'s floor, as on its first visit");
        assert!(trip.pool.peak <= trip.pool.before + pool.floor, "trip {visit}: {trip:?}");
        if visit > 0 {
            assert!(stats.mesh_pool_capacity < trip.pool.before, "trip {visit}: the last room's given back");
            assert!(pool.compactions > compactions, "trip {visit}: it compacted");
        }
        // What the arrival let go of goes back to the device once the fence lets it.
        walk.drain();
        assert_eq!(walk.renderer.stats().mesh_pool.retired, 0);
    }
}

/// A trip under streaming arrives at its textures' plan, not by the arrival's bound (M5 Z2; the final batch's
/// zone trip was held on its wipe for ever): the camera fitted to one corner of each room reads only some of its
/// cells' textures, and those no view reads are at their plan, their tails, once the views are estimated.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_under_streaming_arrives_though_no_view_reads_some_textures() {
    let zone = SyntheticZone { texture: 4, ..SMALL };
    let mut walk = Walk::rooms(zone, 2, no_limits(), Vec::new());
    walk.content.set_texture_streaming(true);
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    for (visit, to) in [0, 1, 0].into_iter().enumerate() {
        let trip = walk.trip(to, small_settings());
        let stats = walk.content.texture_streaming_stats();
        assert!(stats.streaming, "{stats:?}");
        assert_eq!(stats.arrival.held_to_bound, 0, "trip {visit}: at its plan, not let go at the bound");
        assert!(trip.pool.frames < crate::ARRIVAL_HOLD, "trip {visit}: {trip:?}");
    }
}

/// A stand's "zone's grid" part waits for no read (M5 X3): the part before it, which finds the zone, asks for
/// the zone's probe grid and sky material too, so their reads land while a boot screen draws between the two,
/// and lighting the zone only mounts and uploads what has come. It waited on the frame's thread for both, about
/// 11 ms of a 22 to 27 ms boot frame on an M5.
#[test]
#[ignore = "needs a GPU"]
fn lighting_a_zone_stood_in_waits_for_no_read() {
    use sapphire_core::frame_loads::{self, InPlay};

    let looks = [RoomLook { grid: Some(vec![12.0]), sky: true, ..RoomLook::default() }];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    let figure = walk.scene.figure();
    let show = ZoneShow {
        stem: "room_0",
        at: "16, 0, 16, 0",
        walk: None,
        settings: small_settings(),
        pose: RenderPose::default(),
        figure,
    };
    let standing = walk.scene.begin_stand_in_zone(show, &mut walk.content).expect("the zone found");
    // The boot screen's frame between the parts: what was asked for lands, off the frame's thread.
    let (server, _) = walk.content.streaming_parts();
    while server.wait(Duration::from_secs(5)) {}

    let start = frame_loads::loads();
    let in_play = InPlay::begin();
    let standing =
        walk.scene.light_zone(standing, &mut walk.content, &mut walk.renderer, &walk.gpu).expect("lit");
    drop(in_play);
    let loads = frame_loads::loads();
    assert_eq!(loads, start, "lighting the zone read, decoded or built nothing on the frame's thread");
    assert!(walk.content.zone_probe_grid().is_some(), "its grid on the renderer");
    assert!(walk.content.zone_sky_material().is_some(), "and its sky");
    walk.scene
        .finish_stand_in_zone(standing, &mut walk.content, &mut walk.renderer, &walk.gpu)
        .expect("the zone stood in");
}

/// A tool's weather stays declared once the zone it was declared with opens (a fix after M6 Z1c's review): the zone's
/// load said it again without, so a renderer made anew under a tool's storm (a lost device) built every receiver
/// without the deck's shadow, and its first frame with a deck built them all again.
#[test]
#[ignore = "needs a GPU"]
fn a_tools_weather_stays_declared_once_its_zone_opens() {
    let looks = [RoomLook::default()];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.content.expect_weather(crate::LaidWeather { storms: true, covers: true, wet: false });
    walk.content.expect_zone("room_0").expect("declared");
    let declared = walk.content.pipeline_inventory();
    assert!(declared.storm_sky && declared.cover_surfaces, "declared: {declared:?}");
    let figure = walk.scene.figure();
    let show = ZoneShow {
        stem: "room_0",
        at: "16, 0, 16, 0",
        walk: None,
        settings: small_settings(),
        pose: RenderPose::default(),
        figure,
    };
    walk.scene.stand_in_zone(show, &mut walk.content, &mut walk.renderer, &walk.gpu).expect("stood in");
    let open = walk.content.pipeline_inventory();
    assert!(open.storm_sky && open.cover_surfaces, "open: {open:?}");
}

/// [`small_settings`] with `entities` and `grass` chunks a frame: a budget the foliage field's tests can outrun.
fn field_settings(entities: u32, grass: u32) -> StreamSettings {
    let settings = small_settings();
    StreamSettings { budget: StreamBudget { entities, grass_chunks: grass, ..settings.budget }, ..settings }
}

impl Walk {
    /// What the foliage field holds against what the zone's cells hold on their way to it (M6 G2d), after a
    /// frame: every cell held is in the field, every plant held with it, and the field holds nothing else.
    fn field_follows_its_cells(&self, frame: u32) {
        let cells = self.content.zone_field_stats();
        let field = self.renderer.stats().foliage_field;
        assert_eq!(field.cells, cells.cells, "frame {frame}: the field holds the cells held, {cells:?}");
        assert_eq!(
            field.plants, cells.plants,
            "frame {frame}: every plant held is in the field: {cells:?}, {field:?}"
        );
    }

    /// The content's update and a pass of the zone's streaming with no frame drawn, as a capture settles.
    fn stream_without_frame(&mut self) {
        self.content.update(&mut self.renderer, &self.gpu);
        self.scene.place_zone(&mut self.content);
    }
}

/// The zone's cells reach the foliage field (M6 G2b, proved here for G2d): a cell's plants whole the frame after
/// the streamer activates it, none lost, and a cell the focus leaves goes out of the field. Its grass is the
/// ring's (M6 W15a), placed over a terrain's cover by the zone's grass document; the synthetic zone has neither,
/// so it grows none here. The ring's cap, nearest-first order and margin are `sapphire_world::field::ring`'s
/// tests, a grass chunk let go of leaving the cells is `sapphire_world::field`'s, and the grass placed is the
/// `grass-ring-*` goldens'. The stage's glue between them (a chunk the ring lets go of taken out of the cells, a
/// take skipping one let go while its job ran, the streamer's `grass_chunks` reaching the ring) has no test
/// yet: each runs through a zone's grass bed, which needs a terrain, so it waits on a synthetic terrain fixture
/// (W15a's row, Owed).
#[test]
#[ignore = "needs a GPU"]
fn a_zones_cells_reach_the_field_at_once_and_leave_it_with_the_focus() {
    let mut walk = Walk::foliage(SMALL, field_settings(1_000, 2), Vec3::new(16.0, 0.0, 16.0));
    // An incompatible kind from an older pack must fail before it can replace this field.
    let ordinary = walk.content.streaming_parts().0.load_with(CHARACTER, LoadPriority::Critical).unwrap();
    let error = walk.content.check_field_meshes(&[ordinary]).expect_err("no foliage stream");
    assert!(error.contains("kinds[0].model") && error.contains(&CHARACTER.to_string()), "{error}");
    let mut activated = walk.scene.stream_stats().expect("a zone is open").scatter_sets;
    let mut frames = 0;
    // In the west half, where the plants are.
    for frame in 0..200 {
        walk.frame();
        frames += 1;
        let cells = walk.content.zone_field_stats();
        assert!(walk.content.zone_field_kinds_in(), "frame {frame}: the kinds were set as the zone opened");
        assert_eq!(walk.renderer.stats().foliage_field.kinds, 2, "frame {frame}");
        assert_eq!(cells.cells, activated, "frame {frame}: the cells the streamer held the frame before");
        assert_eq!(cells.grass_queued, 0, "frame {frame}: no terrain, no grass: {cells:?}");
        walk.field_follows_its_cells(frame);
        activated = walk.scene.stream_stats().expect("a zone is open").scatter_sets;
        if cells.cells == activated && frame > 2 {
            break;
        }
    }
    let held = walk.content.zone_field_stats();
    assert!(held.cells >= 2 && held.plants > 0 && frames < 200, "{held:?} after {frames} frames");

    // Off past the zone's east edge, where none grow: the cells left go.
    walk.look_from(Vec3::new(240.0, 0.0, 240.0));
    let mut removed = 0;
    for frame in 0..200 {
        walk.frame();
        let cells = walk.content.zone_field_stats();
        removed += cells.removed;
        walk.field_follows_its_cells(frame);
        if cells.cells == 0 && removed > 0 {
            break;
        }
    }
    let field = walk.renderer.stats().foliage_field;
    assert!(removed >= held.cells, "every cell held was taken out: {removed}");
    assert_eq!((field.cells, field.plants), (0, 0), "nothing left behind: {field:?}");
}

/// A zone's far trees (M6 W16c) stand in for every cell whose set the streamer doesn't hold: once they're in, the
/// field holds each of the zone's trees once, every frame, whatever the streamer holds, as the focus walks in and
/// then off past the zone's edge, and its far trees stay with it. The stage waits for them to settle.
#[test]
#[ignore = "needs a GPU"]
fn a_zones_far_trees_stand_in_for_each_cell_it_doesnt_hold_every_frame() {
    // The synthetic zone's west half: `x + 1` trees a cell, `side` cells a column.
    let trees: u32 = (0..SMALL.side / 2).map(|x| (x as u32 + 1) * SMALL.side as u32).sum();
    let mut walk = Walk::far_foliage(SMALL, field_settings(1_000, 2), Vec3::new(16.0, 0.0, 16.0));
    let mut settled = None;
    for frame in 0..200 {
        walk.frame();
        walk.field_follows_its_cells(frame);
        let cells = walk.content.zone_field_stats();
        if cells.far_trees > 0 {
            assert_eq!(cells.far_trees, trees, "frame {frame}: every tree of the zone's in the list");
            assert_eq!(cells.plants, trees, "frame {frame}: each tree once, own or far: {cells:?}");
        }
        if walk.content.zone_field_settled() && cells.far_trees > 0 && frame > 2 {
            settled = Some(cells);
            break;
        }
    }
    let settled = settled.expect("the far trees settled");
    assert!(settled.far_cells > 0, "some cells unheld by the streamer: {settled:?}");
    let streamed = walk.scene.stream_stats().expect("a zone is open").scatter_sets;
    assert!(streamed > 0 && streamed < SMALL.side as u32 * SMALL.side as u32 / 2, "{streamed} sets held");
    let field = walk.renderer.stats().foliage_field;
    assert!(field.far_trees > 0 && field.far_trees < trees && field.plants == trees, "{field:?}");

    // Off past the zone's east edge: the sets go, and their far trees take their place.
    walk.look_from(Vec3::new(240.0, 0.0, 240.0));
    for frame in 0..200 {
        walk.frame();
        walk.field_follows_its_cells(frame);
        let cells = walk.content.zone_field_stats();
        assert_eq!(cells.plants, trees, "frame {frame}: each tree once: {cells:?}");
        if cells.far_cells == (SMALL.side * SMALL.side / 2) as u32 {
            break;
        }
    }
    let cells = walk.content.zone_field_stats();
    assert_eq!(
        cells.far_cells,
        (SMALL.side * SMALL.side / 2) as u32,
        "every cell with trees, by its far trees"
    );
    assert_eq!(walk.renderer.stats().foliage_field.far_trees, trees);
}

/// An editor's preview of a zone's foliage declares its grass with its plants, as a zone's load does: the field's
/// pipelines are built once, as its grass draws them, and not a second time as its kinds go in.
#[test]
#[ignore = "needs a GPU"]
fn a_previewed_field_builds_its_grass_pipelines_once() {
    let look = RoomLook { foliage: true, ..RoomLook::default() };
    let mut walk = Walk::dressed_rooms(SMALL, std::slice::from_ref(&look), no_limits());
    let (server, _) = walk.content.streaming_parts();
    server.mount_now(&room_pack(0)).expect("the room's pack");
    assert!(!walk.renderer.field_draws_grass_edge());
    let foliage = SyntheticZone::room_foliage_id(0);
    walk.content.preview_zone_field(foliage, &[], &mut walk.renderer, &walk.gpu).expect("the preview");
    assert!(walk.renderer.field_draws_grass_edge(), "the preview's own prewarm declares the grass");
    // Its kinds go in at the next update.
    walk.frame();
    assert_eq!(walk.renderer.stats().foliage_field.kinds, 2);
}

/// A recook of a zone's foliage as the game runs sets its kinds again: a scatter set names a kind by its place in the
/// foliage it was cooked with, and the streamer places a recooked set at once. Here a kind goes, then comes back; and
/// goes, comes with a mesh that doesn't read or that no pack holds, and stands once a later pack mends the mesh alone.
#[test]
#[ignore = "needs a GPU"]
fn a_recooked_zones_plants_draw_their_new_kinds() {
    let look = RoomLook { foliage: true, ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&look), no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, small_settings());
    walk.settle();
    walk.frame();
    let first = walk.renderer.stats().foliage_field;
    assert!(first.kinds == 2 && first.plants > 0, "{first:?}");
    let tree_alone = RoomLook { tree_alone: true, ..look.clone() };
    let bad_grass = RoomLook { bad_grass: true, ..look.clone() };
    let lost_grass = RoomLook { lost_grass: true, ..look.clone() };
    let cooks = [
        (&tree_alone, 1),
        (&look, 2),
        (&tree_alone, 1),
        (&bad_grass, 0),
        (&look, 2),
        (&tree_alone, 1),
        (&lost_grass, 0),
        (&look, 2),
    ];
    for (look, kinds) in cooks {
        let recooked = dressed_room(SMALL, 0, 1, look);
        source.insert(&room_pack(0), recooked);
        walk.content.remount(&room_pack(0)).expect("the new pack");
        let mut frames = 0;
        loop {
            walk.frame();
            let field = walk.renderer.stats().foliage_field;
            // Nothing says the mesh failed but its kinds staying away.
            if kinds == 0 && frames == 200 {
                assert_eq!((field.kinds, field.plants), (0, 0), "{field:?}");
                break;
            }
            if kinds > 0 && field.kinds == kinds && field.plants == first.plants {
                break;
            }
            frames += 1;
            assert!(frames < 2_000, "the recooked foliage's {kinds} kinds never came: {field:?}");
            std::thread::sleep(Duration::from_micros(200));
        }
        if kinds > 0 {
            walk.field_follows_its_cells(frames);
        }
    }
}

/// A trip from a zone with foliage into another with foliage (M6 G2b, proved here for G2d): the coming zone's kinds
/// and their meshes are in before its arrival ends, the field never holds the last zone's plants in the next,
/// and the last zone's meshes are held until the field has let them go.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_brings_the_plants_of_the_zone_it_arrives_in() {
    let settings = small_settings();
    // Three rooms, so that room 1's exit leads on to room 2 and nothing comes back for room 0.
    let looks = [
        RoomLook { foliage: true, ..RoomLook::default() },
        RoomLook { foliage: true, ..RoomLook::default() },
        RoomLook::default(),
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.settle();
    walk.frame();
    let mesh = |room: u32| [0, 1].map(|kind| SyntheticZone::room_foliage_mesh(room, kind));
    assert!(mesh(0).iter().all(|&id| walk.content.mesh_on_renderer(id).is_some()), "room 0's kinds' meshes");
    let first = walk.renderer.stats().foliage_field;
    assert!(first.kinds == 2 && first.plants > 0, "room 0's plants drawn: {first:?}");
    assert!(first.atlas_bytes > 0, "room 0's tree with its impostor atlas (M6 W16): {first:?}");
    walk.field_follows_its_cells(0);

    // Room 1 comes under the prefetch: its foliage and its kinds' meshes read beside its look.
    let target = room(1);
    walk.scene.prefetch_zone(target.clone(), settings);
    walk.scene.hurry_zone(target.zone);
    let mut frames = 0;
    while walk.scene.zone_load(target.zone) != ZoneLoad::Ready {
        walk.frame();
        frames += 1;
        assert!(frames < 100_000, "it never came");
        std::thread::sleep(Duration::from_micros(100));
    }
    assert!(
        mesh(1).iter().all(|&id| walk.content.is_resident(id)),
        "room 1's kinds' meshes came with its look"
    );
    walk.scene.arrive_in_zone(target.zone, &mut walk.content).expect("it's ready");
    // Until the field lets them go, room 0's meshes stay on the renderer.
    assert!(mesh(0).iter().all(|&id| walk.content.mesh_on_renderer(id).is_some()), "held for the field");
    let mut arriving = 0;
    while !walk.scene.zone_arrived(&walk.content) {
        walk.frame();
        // From the arrival's first frame the field holds the cells of the zone arrived in alone, none of the last's.
        walk.field_follows_its_cells(arriving);
        arriving += 1;
        assert!(arriving < 1_000, "{:?}", walk.scene.stream_stats());
    }
    // The wipe lifts on the new zone's kinds, their meshes on the renderer.
    assert!(walk.content.zone_field_kinds_in());
    assert!(mesh(1).iter().all(|&id| walk.content.mesh_on_renderer(id).is_some()), "room 1's kinds' meshes");
    assert_eq!(walk.renderer.stats().foliage_field.kinds, 2);
    // Its tree's impostor atlas too (M6 W16): the coming look waited for it, so the arrival draws it at once, from
    // its tail until the level above it lands (M6 W16b).
    let lifted = walk.renderer.stats().foliage_field;
    assert!(
        lifted.atlas_bytes > 0 && lifted.atlas_bytes <= first.atlas_bytes,
        "room 1's atlas as the wipe lifts: {lifted:?}"
    );
    walk.scene.end_arrival(&mut walk.content);
    for frame in 0..400 {
        walk.frame();
        walk.field_follows_its_cells(arriving + frame);
        let atlas_bytes = walk.renderer.stats().foliage_field.atlas_bytes;
        if walk.content.zone_field_settled() && atlas_bytes == first.atlas_bytes && frame > 0 {
            break;
        }
    }
    let arrived = walk.renderer.stats().foliage_field;
    assert_eq!(arrived.plants, first.plants, "room 1's plants, as many as room 0's: {arrived:?}");
    assert_eq!(arrived.atlas_bytes, first.atlas_bytes, "room 1's atlas whole: {arrived:?}");
    // And once what the trip let go of has gone, room 0's meshes are off the renderer.
    walk.holds();
    let mounted = walk.content.streaming_parts().0.is_mounted(&room_pack(0));
    let field = walk.renderer.stats().foliage_field;
    assert!(
        mesh(0).iter().all(|&id| walk.content.mesh_on_renderer(id).is_none()),
        "room 0's let go (its pack mounted: {mounted}; the field: {field:?})"
    );
    assert!(mesh(1).iter().all(|&id| walk.content.mesh_on_renderer(id).is_some()));
}

/// A trip into a zone with far trees (M6 W16c) brings them with its look, as it brings its kinds: from the first
/// frame the field holds any of the arrived zone's plants, under the wipe, it holds every tree of the zone, its own
/// set's or its far trees', so its horizon never fills in after its near cells.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_brings_the_far_trees_of_the_zone_it_arrives_in() {
    let settings = small_settings();
    let trees: u32 = (0..SMALL.side / 2).map(|x| (x as u32 + 1) * SMALL.side as u32).sum();
    let looks = [
        RoomLook { foliage: true, ..RoomLook::default() },
        RoomLook { foliage: true, far_trees: true, ..RoomLook::default() },
        RoomLook::default(),
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.settle();
    walk.frame();
    assert_eq!(walk.renderer.stats().foliage_field.far_trees, 0, "room 0 names no far trees");

    let target = room(1);
    walk.scene.prefetch_zone(target.clone(), settings);
    walk.scene.hurry_zone(target.zone);
    let mut frames = 0;
    while walk.scene.zone_load(target.zone) != ZoneLoad::Ready {
        walk.frame();
        frames += 1;
        assert!(frames < 100_000, "it never came");
        std::thread::sleep(Duration::from_micros(100));
    }
    assert!(
        walk.content.is_resident(SyntheticZone::room_far_trees_id(1)),
        "room 1's far trees came with its look"
    );
    walk.scene.arrive_in_zone(target.zone, &mut walk.content).expect("it's ready");
    // The first frame the field draws room 1's kinds, it holds every tree of room 1, its own set's or its far trees'.
    let mut frames = 0;
    loop {
        walk.frame();
        frames += 1;
        if walk.renderer.stats().foliage_field.plants > 0 {
            break;
        }
        assert!(frames < 100, "room 1's plants never came: {:?}", walk.content.zone_field_stats());
    }
    let cells = walk.content.zone_field_stats();
    assert_eq!(cells.far_trees, trees, "frame {frames}: the list in with the kinds: {cells:?}");
    let field = walk.renderer.stats().foliage_field;
    assert_eq!(field.plants, trees, "frame {frames}: every tree once, own or far: {field:?}");
    assert!(field.far_trees > 0, "{field:?}");
}

/// A zone whose far trees (M6 W16c) are in no mounted pack can still be travelled to: the coming look warns and asks
/// for none, as it does an impostor atlas it can't find, and the zone draws no tree past its cells.
#[test]
#[ignore = "needs a GPU"]
fn a_trip_arrives_in_a_zone_whose_far_trees_are_in_no_pack() {
    let settings = small_settings();
    let looks = [
        RoomLook { foliage: true, ..RoomLook::default() },
        RoomLook { foliage: true, far_trees: true, far_trees_unpacked: true, ..RoomLook::default() },
        RoomLook::default(),
    ];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.settle();
    walk.trip(1, settings);
    walk.settle();
    walk.frame();
    let field = walk.renderer.stats().foliage_field;
    assert!(field.plants > 0 && field.far_trees == 0, "room 1's own plants, no far trees: {field:?}");
}

/// A zone's far trees in no mounted pack come once a later pack holds them, the zone itself as it was.
#[test]
#[ignore = "needs a GPU"]
fn a_zones_far_trees_in_no_pack_come_with_a_later_one() {
    let look = |far_trees_unpacked| RoomLook {
        foliage: true,
        far_trees: true,
        far_trees_unpacked,
        ..RoomLook::default()
    };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &[look(true)], no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, small_settings());
    walk.settle();
    walk.frame();
    assert_eq!(walk.content.zone_field_stats().far_trees, 0, "no pack holds them");
    source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, &look(false)));
    walk.content.remount(&room_pack(0)).expect("a new cook");
    let mut frames = 0;
    while walk.content.zone_field_stats().far_trees == 0 {
        walk.frame();
        frames += 1;
        assert!(frames < 2_000, "the far trees never came: {:?}", walk.content.zone_field_stats());
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// A new renderer (a device lost, or the sandbox's new tier: M6 W16) takes the zone's foliage, its kinds' meshes
/// and its trees' impostor atlases, so its field has the atlas from its first update (from its tail, M6 W16b, and
/// whole once its level rises again) and draws every plant it had. No tree here stands past a level distance's last
/// switch (the zone is 128 m, its cells held to 32 m), so none draws as an impostor: what's proved is the atlas on
/// the new renderer, not an impostor drawn from it (the field's GPU tests draw those).
#[test]
#[ignore = "needs a GPU"]
fn a_new_renderer_draws_the_zones_plants_with_their_impostor_atlases() {
    let mut walk = Walk::foliage(SMALL, field_settings(1_000, 2), Vec3::new(16.0, 0.0, 16.0));
    walk.settle();
    walk.frame();
    let before = walk.renderer.stats().foliage_field;
    assert!(before.kinds == 2 && before.plants > 0 && before.atlas_bytes > 0, "{before:?}");

    let _old = walk.content.renderer_rebuilt();
    let mut renderer = Renderer::new(&walk.gpu, FORMAT, RenderSettings::default()).expect("renderer");
    walk.content.character(&mut renderer, &walk.gpu).expect("the character");
    walk.scene.set_zone_meshes(&mut walk.content, &mut renderer, &walk.gpu);
    walk.renderer = renderer;
    walk.scene.resend_instances();
    walk.frame();
    let after = walk.renderer.stats().foliage_field;
    assert_eq!(after.kinds, before.kinds, "the kinds, set at the first update: {after:?}");
    // The atlas comes with them, from its tail until its level rises again (M6 W16b).
    assert!(
        after.atlas_bytes > 0 && after.atlas_bytes <= before.atlas_bytes,
        "the tree's atlas with them: {after:?}"
    );
    for frame in 0..400 {
        walk.frame();
        let field = walk.renderer.stats().foliage_field;
        if walk.content.zone_field_settled() && field.atlas_bytes == before.atlas_bytes && frame > 0 {
            break;
        }
    }
    walk.field_follows_its_cells(0);
    let settled = walk.renderer.stats().foliage_field;
    assert_eq!(settled.plants, before.plants, "every plant it had");
    assert_eq!(settled.atlas_bytes, before.atlas_bytes, "the atlas whole again: {settled:?}");
}

/// A tier change takes the zone's impostor atlases to its top (M6 W16b): Desktop-Low lets go of the level above each
/// atlas's tail, off the GPU and out of the asset server, and Desktop-High loads it from the pack again and raises
/// each texture to it. Either way the field takes the atlases again under its plants, building nothing. Mobile-High
/// takes them whole, as Desktop-High does.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_takes_the_impostor_atlases_to_its_top_and_builds_nothing() {
    use sapphire_render::quality::{TierId, TierTable};
    let mut walk = Walk::foliage(SMALL, field_settings(1_000, 2), Vec3::new(16.0, 0.0, 16.0));
    walk.settle();
    walk.frame();
    // Two maps a kind, RGBA8: the tail from half the side down to 1 × 1, and the level above it.
    let side = sapphire_synthetic_zone::IMPOSTOR_SIDE;
    let half_side = side / 2;
    let tail: u64 = (0..=half_side.ilog2()).map(|level| u64::from(half_side >> level).pow(2) * 4).sum();
    let (whole, half) = (2 * (tail + u64::from(side * side * 4)), 2 * tail);
    let levels_resident = |walk: &Walk| walk.content.stats().resident[AssetKind::TextureLevel.index()];
    let before = walk.renderer.stats();
    assert_eq!((before.foliage_field.atlas_bytes, before.foliage_field.atlas_levels_skipped), (whole, 0));
    assert!(levels_resident(&walk) > 0, "the levels above the tails, loaded");
    let tiers = TierTable::shipped();
    for (tier, bytes, skipped) in [
        (TierId::DesktopLow, half, 2),
        (TierId::DesktopHigh, whole, 0),
        (TierId::DesktopLow, half, 2),
        (TierId::MobileHigh, whole, 0),
    ] {
        walk.content.set_tier(tiers.get(tier));
        for _ in 0..100 {
            walk.frame();
            if walk.renderer.stats().foliage_field.atlas_bytes == bytes && walk.content.zone_field_settled() {
                break;
            }
        }
        walk.frame();
        let stats = walk.renderer.stats();
        let field = stats.foliage_field;
        assert_eq!((field.atlas_bytes, field.atlas_levels_skipped), (bytes, skipped), "{tier}: {field:?}");
        assert_eq!(field.plants, before.foliage_field.plants, "{tier}: the plants stay");
        assert_eq!(
            levels_resident(&walk) > 0,
            skipped == 0,
            "{tier}: the levels above the tails, held or let go"
        );
        assert_eq!(field.pipelines, before.foliage_field.pipelines, "{tier}");
        assert_eq!(stats.pipelines.first_use_builds, before.pipelines.first_use_builds, "{tier}");
        assert_eq!(stats.pipelines.frame_thread_builds, before.pipelines.frame_thread_builds, "{tier}");
    }
}

/// An atlas's level that lands draws through the field in the frame it lands (a fix after M6 W16b's review): the field
/// takes the kinds' atlases again after the stage's texture levels follow, so every frame's atlas bytes are those
/// of the textures' tops on the GPU that frame, through Desktop-Low's lowering and Desktop-High's raise.
#[test]
#[ignore = "needs a GPU"]
fn a_raised_impostor_atlas_draws_in_the_frame_its_level_lands() {
    use sapphire_render::quality::{TierId, TierTable};
    let mut walk = Walk::foliage(SMALL, field_settings(1_000, 2), Vec3::new(16.0, 0.0, 16.0));
    walk.settle();
    walk.frame();
    let atlases = walk.content.zone_field_atlases();
    assert_eq!(atlases.len(), 2, "the tree's two maps");
    // RGBA8: the tail from half the side down to 1 × 1, and the level above it.
    let side = sapphire_synthetic_zone::IMPOSTOR_SIDE;
    let half_side = side / 2;
    let tail: u64 = (0..=half_side.ilog2()).map(|level| u64::from(half_side >> level).pow(2) * 4).sum();
    let on_gpu = |walk: &Walk| -> u64 {
        let top = |id| walk.content.texture_top(id).expect("on the renderer").0;
        atlases.iter().map(|&id| tail + if top(id) == 0 { u64::from(side * side * 4) } else { 0 }).sum()
    };
    let tiers = TierTable::shipped();
    let mut raised = 0;
    for tier in [TierId::DesktopLow, TierId::DesktopHigh] {
        walk.content.set_tier(tiers.get(tier));
        let wanted =
            if tier == TierId::DesktopLow { 2 * tail } else { 2 * (tail + u64::from(side * side * 4)) };
        for frame in 0.. {
            let before = on_gpu(&walk);
            walk.frame();
            let (now, drawn) = (on_gpu(&walk), walk.renderer.stats().foliage_field.atlas_bytes);
            assert_eq!(drawn, now, "{tier}, frame {frame}: the field draws the tops on the GPU");
            raised += usize::from(now > before);
            if now == wanted {
                break;
            }
            assert!(frame < 200, "{tier}: never at {wanted} bytes, {now}");
        }
    }
    assert!(raised > 0, "a raise was drawn");
}

/// A capture's raise reaches the field before the capture's frame (a fix after W16b's review): from Desktop-Low, a
/// settle's update on Desktop-High binds the atlases and asks for their levels, and the capture's
/// `finish_texture_levels` raises them and gives the field the whole atlases, so a one-frame capture draws them.
#[test]
#[ignore = "needs a GPU"]
fn a_captures_raise_gives_the_field_the_whole_impostor_atlases() {
    use sapphire_render::quality::{TierId, TierTable};
    let mut walk = Walk::foliage(SMALL, field_settings(1_000, 2), Vec3::new(16.0, 0.0, 16.0));
    let tiers = TierTable::shipped();
    walk.content.set_tier(tiers.get(TierId::DesktopLow));
    walk.settle();
    walk.frame();
    let half = walk.renderer.stats().foliage_field.atlas_bytes;
    assert_eq!(walk.content.zone_field_atlas_state().1, half, "Desktop-Low's tails");
    walk.content.set_tier(tiers.get(TierId::DesktopHigh));
    walk.content.update(&mut walk.renderer, &walk.gpu);
    assert_eq!(walk.content.zone_field_atlas_state().1, half, "the settle's update raises nothing yet");
    walk.content.finish_texture_levels(&mut walk.renderer, &walk.gpu);
    let given = walk.content.zone_field_atlas_state().1;
    assert!(given > half, "the capture's raise, given to the field: {given} against the tails' {half}");
    walk.frame();
    assert_eq!(walk.renderer.stats().foliage_field.atlas_bytes, given, "and drawn in the next frame");
}

/// The prefetched levels above the atlases' tails are let go once the stage's texture levels hold the atlases
/// (a fix after W16b's review), so a level they give back leaves the server and comes again: each atlas asked down to
/// its tail and back to the stage's choice rises whole again.
#[test]
#[ignore = "needs a GPU"]
fn an_impostor_atlas_given_back_rises_again() {
    let mut walk = Walk::foliage(SMALL, field_settings(1_000, 2), Vec3::new(16.0, 0.0, 16.0));
    walk.settle();
    walk.frame();
    let atlases = walk.content.zone_field_atlases();
    let tops = |walk: &Walk| -> Vec<u32> {
        atlases.iter().map(|&id| walk.content.texture_top(id).expect("on the renderer").0).collect()
    };
    // A settle waits for the zone's places, not for the levels above the atlases' tails.
    for frame in 0.. {
        if tops(&walk).iter().all(|&top| top == 0) {
            break;
        }
        assert!(frame < 400, "never whole: {:?}", tops(&walk));
        walk.frame();
    }
    walk.frame();
    assert_eq!(walk.content.zone_field_atlas_state().0, 0, "the prefetch let go once the atlases were held");
    let whole = walk.renderer.stats().foliage_field.atlas_bytes;
    for &id in &atlases {
        walk.content.want_texture_top(id, Some(1));
    }
    for frame in 0.. {
        walk.frame();
        if tops(&walk).iter().all(|&top| top == 1) {
            break;
        }
        assert!(frame < 200, "never lowered");
    }
    for &id in &atlases {
        walk.content.want_texture_top(id, None);
    }
    for frame in 0.. {
        walk.frame();
        if tops(&walk).iter().all(|&top| top == 0) {
            break;
        }
        assert!(frame < 400, "a level given back never came again: {:?}", tops(&walk));
    }
    walk.frame();
    assert_eq!(walk.renderer.stats().foliage_field.atlas_bytes, whole, "drawn whole again");
}

/// A capture's settle (M6 G2b's `Scene::zone_streaming_unsettled`, proved here for G2d): each reason the zone's
/// streaming hasn't settled is reached and named, and it settles once each has cleared.
#[test]
#[ignore = "needs a GPU"]
fn a_zones_streaming_settles_only_once_every_reason_has_cleared() {
    // A place's entities one a frame, and a grass chunk a frame: each reason lasts a while.
    let mut walk = Walk::foliage(SMALL, field_settings(1, 1), Vec3::new(16.0, 0.0, 16.0));
    let why = |walk: &Walk| walk.scene.zone_streaming_unsettled(&walk.content).map(|(why, _)| why);
    let mut seen: Vec<&'static str> = Vec::new();
    let mut note = |walk: &Walk| {
        let reason = why(walk);
        if let Some(reason) = reason.filter(|reason| !seen.contains(reason)) {
            seen.push(reason);
        }
        reason
    };
    let settle = |walk: &mut Walk, note: &mut dyn FnMut(&Walk) -> Option<&'static str>| {
        for _ in 0..2_000 {
            if note(walk).is_none() {
                return;
            }
            walk.stream_without_frame();
        }
        panic!("it never settled: {:?}", why(walk));
    };
    settle(&mut walk, &mut note);
    // Settled: a hold let go looks again at the next pass's focus, which hasn't scanned the zone.
    let zone = walk.scene.zone.as_mut().expect("a zone is open");
    zone.streamer.hold(true);
    zone.streamer.hold(false);
    assert_eq!(note(&walk), Some("its streamer hasn't scanned the zone"));
    settle(&mut walk, &mut note);
    // A new renderer takes the kinds again at its next update.
    let _old = walk.content.renderer_rebuilt();
    let mut renderer = Renderer::new(&walk.gpu, FORMAT, RenderSettings::default()).expect("renderer");
    walk.content.character(&mut renderer, &walk.gpu).expect("the character");
    walk.scene.set_zone_meshes(&mut walk.content, &mut renderer, &walk.gpu);
    walk.renderer = renderer;
    walk.scene.resend_instances();
    assert_eq!(note(&walk), Some("the foliage field's kinds aren't in"));
    settle(&mut walk, &mut note);
    // The camera moved: no pass has streamed from where it looks.
    walk.look_from(Vec3::new(48.0, 0.0, 48.0));
    assert_eq!(note(&walk), Some("no pass has streamed from the camera's focus"));
    settle(&mut walk, &mut note);
    eprintln!("reasons seen, in order: {seen:?}");
    for reason in [
        "its streamer hasn't scanned the zone",
        "no pass has streamed from the camera's focus",
        "places in reach have entities to come",
        "the foliage field's kinds aren't in",
        "cells wait to go into the foliage field",
    ] {
        assert!(seen.contains(&reason), "{reason:?} never reached: {seen:?}");
    }
    assert!(walk.content.zone_field_settled());
    // The new renderer has drawn no frame yet: one draws the plants.
    walk.frame();
    assert!(walk.renderer.stats().foliage_field.plants > 0, "{:?}", walk.renderer.stats().foliage_field);
    let stats = walk.scene.stream_stats().expect("a zone is open");
    assert_eq!(stats.unready, 0, "{stats:?}");
}

/// A walk in a zone with scatter builds no pipeline after its load (M6 G2b's owed `zero_hitches` stage test,
/// proved here for G2d): opened under its load, and arrived in by a trip, the field's pipelines were built as
/// the zone came, so its plants draw with nothing built on the frame's thread or at first use.
#[test]
#[ignore = "needs a GPU"]
fn a_walk_among_a_zones_plants_builds_no_pipeline_after_its_load() {
    let settings = small_settings();
    // Opened: its load declares the field's pipelines.
    let mut walk = Walk::foliage(SMALL, settings, Vec3::new(16.0, 0.0, 16.0));
    walk.frame();
    let before = walk.renderer.stats().pipelines;
    for place in [Vec3::new(16.0, 0.0, 48.0), Vec3::new(48.0, 0.0, 80.0), Vec3::new(16.0, 0.0, 16.0)] {
        walk.look_from(place);
        walk.settle();
    }
    let stats = walk.renderer.stats();
    assert!(stats.foliage_field.pipelines > 0 && stats.foliage_field.draws > 0, "{:?}", stats.foliage_field);
    assert_eq!(
        stats.pipelines.first_use_builds,
        before.first_use_builds,
        "{}",
        walk.renderer.first_use_report()
    );
    assert_eq!(stats.pipelines.frame_thread_builds, before.frame_thread_builds);
    // From the open on, its first frame's included: none of the field's built at first use or on a frame.
    let report = walk.renderer.first_use_report().to_string();
    assert!(!report.contains("foliage field"), "{report}");

    // Arrived in by a trip from a zone without foliage: the trip's warm-up builds them off the frame.
    let looks = [RoomLook::default(), RoomLook { foliage: true, ..RoomLook::default() }];
    let mut walk = Walk::dressed_rooms(SMALL, &looks, no_limits());
    walk.look_from(Vec3::new(16.0, 0.0, 16.0));
    walk.trip(0, settings);
    walk.settle();
    let before = walk.renderer.stats();
    assert_eq!(before.foliage_field.pipelines, 0, "a zone without foliage builds none of the field's");
    walk.trip(1, settings);
    walk.settle();
    for place in [Vec3::new(16.0, 0.0, 48.0), Vec3::new(16.0, 0.0, 16.0)] {
        walk.look_from(place);
        walk.settle();
    }
    let after = walk.renderer.stats();
    assert!(after.foliage_field.pipelines > 0 && after.foliage_field.draws > 0, "{:?}", after.foliage_field);
    assert_eq!(
        after.pipelines.first_use_builds,
        before.pipelines.first_use_builds,
        "{}",
        walk.renderer.first_use_report()
    );
    assert_eq!(after.pipelines.frame_thread_builds, before.pipelines.frame_thread_builds);
    let report = walk.renderer.first_use_report().to_string();
    assert!(!report.contains("foliage field"), "{report}");
}

#[cfg(any(feature = "dev", feature = "tools"))]
#[test]
#[ignore = "needs a GPU"]
fn a_recooked_pond_changes_the_draw_and_twin_together() {
    for layout in [false, true] {
        let source = Arc::new(MemoryPackSource::new());
        let pond = RoomLook { water: true, ..RoomLook::default() };
        let mut walk =
            Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&pond), no_limits());
        let pack = room_pack(0);
        if layout {
            walk.scene
                .lay_out_whole_zone(&mut walk.content, &pack, &[], &mut walk.renderer, &walk.gpu)
                .unwrap();
        } else {
            walk.trip(0, small_settings());
        }
        walk.look_from(Vec3::new(8.0, 0.5, 8.0));
        walk.frame();
        assert!(!walk.scene.water_twin().bodies()[0].frozen);
        for (water, frozen) in [(true, true), (true, false), (false, false)] {
            let look = RoomLook { water, frozen, ..RoomLook::default() };
            source.insert(&pack, dressed_room(SMALL, 0, 1, &look));
            walk.content.remount(&pack).expect("a new cook");
            if layout {
                walk.scene.close_layout();
                walk.scene
                    .lay_out_whole_zone(&mut walk.content, &pack, &[], &mut walk.renderer, &walk.gpu)
                    .unwrap();
            }
            let mut frames = 0;
            loop {
                walk.frame();
                let bodies = walk.scene.water_twin().bodies();
                // Even if another cook landed during the layout's uploads, the installed volumes
                // and twin must describe one generation until its replacement is ready.
                let volumes = walk.content.water_volumes();
                assert_eq!(volumes.len(), bodies.len());
                for (volume, body) in volumes.iter().zip(bodies) {
                    assert_eq!(volume.surface == sapphire_zone::WaterSurface::Frozen, body.frozen);
                }
                if bodies.len() == usize::from(water)
                    && bodies.first().is_none_or(|body| body.frozen == frozen)
                {
                    break;
                }
                frames += 1;
                assert!(
                    frames < 1000,
                    "the cook did not reach the water twin (layout={layout}, water={water}, frozen={frozen})"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(walk.content.pipeline_inventory().ice, frozen);
            assert_eq!(walk.renderer.stats().water.shown, u32::from(water));
            assert_eq!(walk.renderer.stats().ice_surfaces.draws, u32::from(frozen));
            assert_eq!(walk.content.water_volumes().len(), usize::from(water));
        }
    }
}

/// A recooked pond whose material is broken, or in no pack, keeps the last water; a later pack with that material good,
/// the zone's own cook unchanged, brings the pond's.
#[cfg(any(feature = "dev", feature = "tools"))]
#[test]
#[ignore = "needs a GPU"]
fn a_recooked_ponds_material_mended_alone_brings_its_water() {
    for found_material in [None, Some(false)] {
        let source = Arc::new(MemoryPackSource::new());
        let pond = RoomLook { water: true, ..RoomLook::default() };
        let mut walk =
            Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&pond), no_limits());
        walk.trip(0, small_settings());
        walk.look_from(Vec3::new(8.0, 0.5, 8.0));
        walk.frame();
        let recook = |walk: &mut Walk, found_material| {
            let look = RoomLook { frozen: true, lost_material: true, found_material, ..pond.clone() };
            source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, &look));
            walk.content.remount(&room_pack(0)).expect("a new cook");
            for _ in 0..200 {
                walk.frame();
                std::thread::sleep(Duration::from_millis(1));
            }
            walk.scene.water_twin().bodies()[0].frozen
        };
        assert!(!recook(&mut walk, found_material), "the last water stays: {found_material:?}");
        assert!(recook(&mut walk, Some(true)), "the pond's own water came: {found_material:?}");
    }
}

/// A zone's crowd stands once a pack holds what no pack did as it opened: its section, or one of its cast's meshes.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn a_crowd_in_no_pack_comes_with_a_later_one() {
    let whole = RoomLook { crowd: Some(Some(2)), ..RoomLook::default() };
    for first in [RoomLook::default(), RoomLook { lost_cast: true, ..whole.clone() }] {
        let source = Arc::new(MemoryPackSource::new());
        let mut walk =
            Walk::dressed_rooms_in(source.clone(), SMALL, std::slice::from_ref(&first), no_limits());
        walk.trip(0, small_settings());
        walk.look_from(Vec3::new(8.0, 0.0, 8.0));
        for _ in 0..200 {
            walk.frame();
            std::thread::sleep(Duration::from_micros(200));
        }
        assert_eq!(walk.scene.ambient_stats().people, 0, "lost cast: {}", first.lost_cast);
        source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, &whole));
        walk.content.remount(&room_pack(0)).expect("a new cook");
        let mut frames = 0;
        while walk.scene.ambient_stats().spawned != 2 {
            walk.frame();
            frames += 1;
            assert!(frames < 5_000, "lost cast: {}, {:?}", first.lost_cast, walk.scene.ambient_stats());
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// A zone's crowd follows its section as the zone recooks: from one that doesn't read to a good one, and on to one with
/// other posts.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn a_recooked_crowd_stands_its_new_people() {
    let look = |posts| RoomLook { crowd: Some(posts), ..RoomLook::default() };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &[look(None)], no_limits());
    walk.trip(0, small_settings());
    walk.look_from(Vec3::new(8.0, 0.0, 8.0));
    for _ in 0..200 {
        walk.frame();
        std::thread::sleep(Duration::from_micros(200));
    }
    assert_eq!(walk.scene.ambient_stats().people, 0, "a section that doesn't read has no one");
    for posts in [2, 5, 1] {
        source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, &look(Some(posts))));
        walk.content.remount(&room_pack(0)).expect("a new cook");
        let mut frames = 0;
        while walk.scene.ambient_stats().people != posts || walk.scene.ambient_stats().spawned != posts {
            walk.frame();
            frames += 1;
            assert!(frames < 5_000, "{posts} posts: {:?}", walk.scene.ambient_stats());
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// A zone's crowd standing takes a recook of what it's made of alone, its section as it was: its cast's mesh and
/// skeleton with more joints pose with as many.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn a_crowd_poses_its_recooked_cast() {
    let look = |cast_joints| RoomLook { crowd: Some(Some(2)), cast_joints, ..RoomLook::default() };
    let joints = |walk: &mut Walk| {
        let world = walk.scene.ecs.world_mut();
        let mut people = world.query::<(&AmbientPerson, &RenderPose)>();
        people.iter(world).map(|(_, pose)| pose.palette().len()).collect::<Vec<_>>()
    };
    let source = Arc::new(MemoryPackSource::new());
    let mut walk = Walk::dressed_rooms_in(source.clone(), SMALL, &[look(0)], no_limits());
    walk.trip(0, small_settings());
    walk.look_from(Vec3::new(8.0, 0.0, 8.0));
    let mut frames = 0;
    while walk.scene.ambient_stats().spawned != 2 {
        walk.frame();
        frames += 1;
        assert!(frames < 5_000, "{:?}", walk.scene.ambient_stats());
        std::thread::sleep(Duration::from_micros(200));
    }
    let before = joints(&mut walk);
    assert_eq!(before.len(), 2);
    let wanted: Vec<_> = before.iter().map(|joints| joints + 2).collect();
    source.insert(&room_pack(0), dressed_room(SMALL, 0, 1, &look(2)));
    walk.content.remount(&room_pack(0)).expect("a new cook");
    let mut frames = 0;
    while joints(&mut walk) != wanted {
        walk.frame();
        frames += 1;
        assert!(frames < 5_000, "the crowd kept its old cast: {:?} joints", joints(&mut walk));
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// A zone's people are listed with their clock, and as cut until they've been posed. By that clock a group goes in which
/// nobody else is, and whoever is cut is taken out of theirs.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn a_zones_people_are_listed_with_their_clock_and_cut_until_theyre_posed() {
    let look = RoomLook { crowd: Some(Some(2)), ..RoomLook::default() };
    let mut walk = Walk::dressed_rooms(SMALL, &[look], no_limits());
    walk.trip(0, small_settings());
    walk.look_from(Vec3::new(8.0, 0.0, 8.0));
    let mut frames = 0;
    while walk.scene.ambient_stats().spawned != 2 {
        walk.frame();
        frames += 1;
        assert!(frames < 5_000, "{:?}", walk.scene.ambient_stats());
        std::thread::sleep(Duration::from_micros(200));
    }
    // Everyone's ticks a step later, and whether they're cut.
    let listed = |walk: &mut Walk| {
        walk.scene.step();
        walk.scene.animate(&walk.content, 1.0, &mut ());
        let world = walk.scene.ecs.world_mut();
        let mut people = world.query_filtered::<Entity, With<AmbientPerson>>();
        let people: Vec<_> = people.iter(world).collect();
        let lines = walk.scene.finished.as_mut().expect("a frame").lines_mut();
        let of = |who| lines.iter().find(|line| line.entity == who).map(|line| (line.ticks, line.cut));
        people.into_iter().filter_map(of).collect::<Vec<_>>()
    };
    let (first, next) = (listed(&mut walk), listed(&mut walk));
    assert_eq!((first.len(), next.len()), (2, 2));
    for (first, next) in first.into_iter().zip(next) {
        assert_eq!((first.1, next.1), (true, false), "cut, and then not");
        assert_eq!(next.0.expect("a clock") - first.0.expect("a clock"), 1.0, "a tick a step");
    }
}

/// Whoever's post greets does so while the book has their greeting, as it's saved while they stand there.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn the_book_says_who_greets() {
    use super::joined::{HANDSHAKE, HoldBook};

    let look = RoomLook { crowd: Some(Some(2)), ..RoomLook::default() };
    let mut walk = Walk::dressed_rooms(SMALL, &[look], no_limits());
    walk.trip(0, small_settings());
    let there = Vec3::new(8.0, 0.0, 8.0);
    walk.look_from(there);
    let mut frames = 0;
    while walk.scene.ambient_stats().spawned != 2 {
        walk.frame();
        frames += 1;
        assert!(frames < 5_000, "{:?}", walk.scene.ambient_stats());
        std::thread::sleep(Duration::from_micros(200));
    }
    let greets = |scene: &Scene| scene.greeter_near(there, 5.0).map(|greeter| (greeter.hold, greeter.apart));
    let shipped = include_str!("../../default_holds.ron");
    assert_eq!(greets(&walk.scene), Some((HANDSHAKE, (0.5, 0.85))));
    let saved =
        |from: &str, to: &str| HoldBook::from_ron(&shipped.replacen(from, to, 1)).expect("a good book");
    walk.scene.set_holds(saved("handshake", "wave"));
    assert_eq!(greets(&walk.scene), None);
    walk.scene.set_holds(saved("(0.5, 0.85)", "(0.4, 0.7)"));
    assert_eq!(greets(&walk.scene), Some((HANDSHAKE, (0.4, 0.7))));
}

/// A walker makes way for the player from where the player was drawn last frame, though whoever plays the player has
/// already moved it for this one.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn a_walker_makes_way_for_where_the_player_was_drawn_last_frame() {
    /// Puts the player somewhere as it lists it, as a script's own does.
    struct Puts(Vec3);

    impl SceneShow for Puts {
        fn place_props(&mut self, _: f32, _: Option<AssetId>, _: &mut sapphire_ground::Placing<'_>) -> bool {
            false
        }

        fn list(
            &mut self,
            scene: &mut Scene,
            _list: &mut crate::bodies::List,
            _content: &Content,
            _alpha: f32,
        ) {
            let player = scene.character;
            let world = scene.world_mut();
            world.get_mut::<RenderTransform>(player).expect("on stage").0 = Mat4::from_translation(self.0);
        }
    }

    let look = RoomLook { crowd: Some(Some(0)), walker: true, ..RoomLook::default() };
    let mut walk = Walk::dressed_rooms(SMALL, &[look], no_limits());
    walk.trip(0, small_settings());
    walk.look_from(Vec3::new(8.0, 0.0, 8.0));
    let mut frames = 0;
    while walk.scene.ambient_stats().spawned != 1 {
        walk.frame();
        frames += 1;
        assert!(frames < 5_000, "{:?}", walk.scene.ambient_stats());
        std::thread::sleep(Duration::from_micros(200));
    }
    // The clock stands still, so the walker moves only to make way.
    let stands = |walk: &mut Walk, player: Vec3| {
        walk.scene.animate(&walk.content, 1.0, &mut Puts(player));
        let world = walk.scene.ecs.world_mut();
        let mut people = world.query_filtered::<&RenderTransform, With<AmbientPerson>>();
        people.single(world).expect("one walker").0
    };
    let away = Vec3::new(0.0, 0.0, -50.0);
    stands(&mut walk, away);
    let alone = stands(&mut walk, away);
    let ahead = alone.transform_point3(Vec3::Z * 1.2);
    assert_eq!(stands(&mut walk, ahead), alone, "the player wasn't there yet when it was last drawn");
    let made_way = stands(&mut walk, away);
    assert!(made_way.w_axis.distance(alone.w_axis) > 0.3, "{made_way} from {alone}");
    assert_eq!(stands(&mut walk, away), alone, "and it's gone again");
}
