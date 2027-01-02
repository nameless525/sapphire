//! A zone's cells as the scene's entities (M3 W2): what hosts [`sapphire_world::streaming`].
//!
//! A cell's mesh is an ordinary entity with a [`RenderMesh`] and a [`RenderTransform`], and a cell's
//! light an ordinary [`RenderLight`], so what activation changes reaches the renderer as the frame's
//! instance deltas and lights, and the packet doesn't know zones exist (R4). A cell's mesh and instances
//! carry its index as a `RenderCell` (M6 J7b), all the renderer knows of a cell: which instances are one.
//! Nothing here runs in a fixed step: a cell's activation is presentation only. A cell's scatter set goes to the
//! content's zone field (M6 G2b), which hands its plants to the renderer's foliage field, a cell's grass a few
//! chunks a frame.
//!
//! The zone lies moved by `-stand` in the world, as the look-dev town's other pieces do, so its focus is
//! the camera's eye moved back. A zone arrived in lies where it is, as its simulation does.
//!
//! # Zones coming next (M3 W4)
//!
//! [`Scene::prefetch_zone`] brings one in over frames, placing nothing, while another's on stage: its pack's
//! mount, then its pipelines, warmed up off the frame (M4 H1), then the zone and its hard references at
//! [`LoadPriority::Prefetch`], then the meshes near where it's arrived at, with
//! [`Streamer::prefetch`]'s limits. So no frame stalls on any of it, on a hub's way there or under a wipe,
//! and nothing's asked for before what draws it is built, so `first_use` stays 0 across a change, as a load
//! screen's [`Content::open_zone`] holds it. What the last zone had goes with [`Scene::arrive_in_zone`].
//!
//! # Zones bring their look (M5 M6)
//!
//! A zone's day, light rigs, probe grid, sky material, wind, weather, fog, atmosphere volumes and wind volumes are
//! its own, as it opens and as a trip arrives in it ([`ZoneLook`]). A zone coming next brings its grid and its sky
//! in with it, its grid's bytes kept aside, since the renderer holds one grid, and what a grid draws through warmed
//! with its pipelines; the arrival puts them on. A zone that names none of something gets the stage's own back. And what the zone
//! arriving prefetches stays mounted, the zone left behind included, so a hub's next zone isn't mounted again
//! on every visit.
//!
//! The frame's weather (M5 L4) comes from four places, each over the last. With no weather plan, or a zone that
//! names none: the shares its weather states accumulated (M6 Y2, `WeatherSystem::shares`: dry with no plan and
//! no override), then the zone's fixed wetness and puddles if it gives them, then its day's keyed wetness and
//! puddles by the keys' share (`TodLook::weather_over`: a day that keys none leaves what is beneath), then a
//! tool's (`Scene::set_weather`, the sandbox's `--weather`). With the zone's own plan (or the stage's, no zone's
//! look on; m6-plan §3): the shares over the day's keyed weather and the zone's fixed weather, which they shadow,
//! then the volumes' and a cutscene's keyed weather, then a tool's. The simulation never reads it.

use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use sapphire_assets::material::Material;
use sapphire_assets::mesh::Mesh;
use sapphire_assets::probes::ProbeGrid;
use sapphire_assets::{
    AssetId, AssetServer, Handle, LoadPriority, LoadState, MountError, MountState, TextureAsset,
    UnmountReport,
};
use sapphire_audio::{Room, RoomShape};
use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_platform::AppInitError;
use sapphire_render::quality::TierId;
use sapphire_render::{
    CellPart, Fog, FramePacket, LightKind, LocalLight, MaterialHandle, MeshHandle, PipelineInventory,
    RenderSettings, Renderer, Weather, Wind, WindVolume,
};
use sapphire_rhi::GpuContext;
use sapphire_world::ambience::ZoneAmbience;
use sapphire_world::effects::{PlacedEffect, WorldEffects};
use sapphire_world::fog_volumes::PlacedFogVolume;
use sapphire_world::light_rig::{CharacterLightRig, LightRigLibrary, LightRigs};
use sapphire_world::streaming::{CellHost, InCell, StreamBudget, StreamSettings, StreamStats, Streamer};
use sapphire_world::tod::weather::WeatherDocument;
use sapphire_world::tod::{KeyedWeather, TimeOfDay, TodTimeline, TodVolume, TodVolumeId};
use sapphire_world::tod::{TodError, TodGroups};
use sapphire_world::weather::lightning::BOLT_EFFECT;
use sapphire_world::weather::{WeatherPlan, WeatherSetup, WeatherSystem};
use sapphire_zone::{
    ArchivedCookedBeam, ArchivedCookedEffect, ArchivedCookedLight, ArchivedCookedProp,
    ArchivedCookedPropLook, ArchivedScatterSet, ArchivedZonePresentation, CookedAtmosphere, CookedFlicker,
    CookedLightShape, CookedVolume, CookedWeatherPlan, Foliage, Print, PropShape, SurfaceMap, WindKind, Zone,
    ZoneFog, ZoneFroxels,
};
use sapphire_zone::{CookedZoneSounds, Floats};

use super::breath;
use super::footprints::{self, Footfall};
use super::{Figure, LOG_TARGET, Lamp, Scene};
use crate::bodies::RenderPose;
use crate::content::{
    ComingWater, Content, DrawnWater, SeaDraw, TwinWater, ZoneSea, drawn_water, twin_water, zone_sea,
};
use crate::darkness::Flickering;
use crate::extract::{RenderBeam, RenderCell, RenderExtract, RenderLight, RenderMesh, RenderTransform};
use crate::floaters::Floater;
use crate::lookdev;
use crate::orbit::OrbitCamera;
use crate::props::PropMesh;
use crate::terrain::{GroundBuild, ZoneGround, ZoneTerrain};
use crate::turntable::Turntable;
use crate::zone_field::{ask_atlases, ask_kind_meshes};

/// The zone stage's camera, as a third-person game's sits behind its character.
const ZONE_CAMERA_HEIGHT: f32 = 1.5;
const ZONE_CAMERA_PITCH: f32 = 10.0;
const ZONE_CAMERA_DISTANCE: f32 = 5.5;
const ZONE_CAMERA_FOV: f32 = 55.0;

/// How a zone streams on a tier: by the class of device it's for, with its cells' proxies where the renderer
/// draws far cells as them (M6 J7b): by `render`, the settings it was given, whose far line
/// (`CullingThresholds::far_proxies`, read only where `view_culling` culls by distance, as the view cull
/// reads it) is the one source of both. And with its far dressing where the tier places it (M6 W22b, the shipped
/// table's `far_dressing`: all but Mobile-Low). Taken when a zone opens, and at a tier change for the zones trips bring
/// from then on ([`SceneShow::tier_changed`](crate::show::SceneShow::tier_changed)), a zone already coming among them
/// ([`Scene::prefetch_zone`]): the open zone keeps what it opened with until it's left, its places laid.
#[must_use]
pub fn stream_settings(tier: TierId, render: &RenderSettings) -> StreamSettings {
    let settings = match tier {
        TierId::DesktopHigh | TierId::DesktopLow => StreamSettings::DESKTOP,
        TierId::MobileHigh | TierId::MobileLow => StreamSettings::MOBILE,
    };
    StreamSettings {
        proxies: render.view_culling.thresholds() && render.culling.far_proxies > 0.0,
        far: super::far_dressing(tier),
        ..settings
    }
}

/// One thing a zone placed.
pub struct ZoneEntity(Placed);

enum Placed {
    /// A terrain stand-in suppressed by a drawn tile. No entity to remove or rebind.
    Suppressed,
    /// A mesh or a light, an entity of the scene's world.
    Entity {
        entity: Entity,
        /// The mesh it draws, for finding on a new renderer. A light has none.
        mesh: Option<AssetId>,
    },
    /// One of its effects, which the world's effects play (M6 N9) and no entity holds.
    Effect(PlacedEffect),
    /// A cell's plants, in the foliage field (M6 G2b), by the cell's coordinates.
    Scatter([i32; 2]),
}

impl ZoneEntity {
    /// Its entity and the mesh it draws, for finding on a new renderer: a light and an effect have none.
    pub(super) fn drawn(&self) -> Option<(Entity, AssetId)> {
        match self.0 {
            Placed::Entity { entity, mesh: Some(mesh) } => Some((entity, mesh)),
            Placed::Suppressed
            | Placed::Entity { mesh: None, .. }
            | Placed::Effect(_)
            | Placed::Scatter(_) => None,
        }
    }
}

/// An open zone: its streamer, and where it lies.
pub struct ZoneStage {
    pub(super) streamer: Streamer<ZoneEntity>,
    /// Its pack, for closing it.
    pack: String,
    /// The zone's origin's place in the world is `-stand`.
    pub(super) stand: Vec3,
    /// Where it streams from, in its own space, until the camera's had a frame there:
    /// [`Scene::arrive_in_zone`] to [`Scene::end_arrival`].
    pub(super) held_focus: Option<[f32; 3]>,
    /// The focus its last streaming pass (a frame's, a stand's or a capture's settle) streamed from, in its own
    /// space: a capture's steps move the camera without streaming, so the streamer's counts are of this focus
    /// until a pass streams the new one.
    streamed_focus: Option<[f32; 3]>,
}

/// Where a way out of a zone leads: an exit, as a show reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneTarget {
    /// The zone asset.
    pub zone: AssetId,
    /// Its pack, which nothing need have mounted.
    pub pack: String,
    /// The ID of the spawner it arrives at, or of the checkpoint: a restarted run's trip home arrives at its
    /// checkpoint.
    pub arrive: u64,
}

/// How far a zone coming next has got ([`Scene::prefetch_zone`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZoneLoad {
    /// On its way. Also: nobody asked.
    Waiting,
    /// The zone and its hard references are resident, and the meshes near where it's arrived at are on the
    /// renderer: [`Scene::arrive_in_zone`] draws from there.
    Ready,
    /// It can't come, and why. The scene keeps what it has on stage, and asking again tries again.
    Failed(String),
}

/// How far along a zone coming next is.
enum Coming {
    /// Whether this request already started or joined a mount. A failure before then belongs to a prior request.
    Mounting {
        asked: bool,
    },
    /// The zone, and what it depends on.
    Zone(Handle<Zone>),
    /// Its day, rigs, weather and volumes' looks, parsed on a job off the frame's thread (exit test 2), the zone in.
    Reading(Handle<Zone>, Receiver<Result<ParsedLook, String>>),
    /// Its pipelines, everything it draws through at once, then the meshes around where it's arrived at, boxed:
    /// a streamer is most of what a zone coming holds.
    Near(Box<Streamer<ZoneEntity>>),
    Failed(String),
}

/// A zone on its way: see the [module docs](self).
pub(super) struct NextZone {
    target: ZoneTarget,
    settings: StreamSettings,
    coming: Coming,
    /// The zone revision read by the parsing job and every step after it.
    version: u32,
    /// Someone's waiting under a wipe.
    hurried: bool,
    /// Where it's arrived at, once it can be read.
    focus: Option<[f32; 3]>,
    /// Its probe grid, sky, reflection probes, water and foliage, coming with it.
    look: ComingLook,
    /// Whether lightning may strike in it, once it's read (M6 Z3, [`WeatherReach::strikes`]): the stage loads the
    /// thunder while it comes ([`Scene::may_thunder`]).
    strikes: bool,
}

/// What of a zone's look comes in with it, ahead of its arrival: its probe grid, whose bytes wait aside in the
/// server until the arrival puts them on the renderer; its sky material, on the renderer beside the app's; and
/// its water bodies' surfaces and materials (M6 W3b), the bodies on the renderer unshown until the arrival shows
/// them. A hub that keeps an exit's pack mounted has them from that pack. They leave with the look: the handles go
/// with it. Its reflection probes (M5 L3) are only named: the arrival asks for them, under its wipe, so the
/// renderer never holds a zone coming's keys beside the zone on stage's (M6 E4).
#[derive(Default)]
struct ComingLook {
    grid: Option<Handle<ProbeGrid>>,
    sky: Option<Handle<Material>>,
    reflections: Option<AssetId>,
    water: ComingWater,
    /// Its terrain's layer table and tiles (M6 W13a), which the arrival gives the renderer.
    terrain: Option<ZoneTerrain>,
    /// Its foliage's kinds, which the arrival sets in the foliage field (M6 G2b), and their meshes, asked for once
    /// it reads: the zone isn't ready until they're in, so its plants are drawn as the wipe lifts.
    foliage: Option<Handle<Foliage>>,
    foliage_meshes: Vec<Handle<Mesh>>,
    /// Its trees' impostor atlases (M6 W16), asked for once every one of the meshes is in and waited for, so
    /// the arrival's field draws them at once; one that fails leaves its kind drawing its coarsest level.
    foliage_atlases: Option<Vec<Handle<TextureAsset>>>,
    /// Its far trees (M6 W16c), asked for with its foliage and waited for, so the arrival's field holds them from its
    /// first frame; ones in no mounted pack are warned of here, ones that fail to load at the arrival, and either way
    /// the zone draws no tree past its cells.
    far_trees: Option<Handle<sapphire_zone::ScatterSet>>,
    /// The layers its terrain paints, for its footsteps, built on a job once its tiles are in (M6 W13c): the
    /// arrival gives them to the stage ([`Scene::ground_layers`]).
    ground: GroundBuild,
    /// Its day, rigs and air, read as the zone came in: one that doesn't read can't come.
    read: Option<ZoneLook>,
    /// What it draws through, as its trip declared it.
    draws: PipelineInventory,
    /// All are in, or the zone names none.
    ready: bool,
}

/// The assets of a zone's look its presentation names: its probe grid, sky material, reflection probes, foliage
/// and far trees (M6 W16c).
type LookNames = (Option<AssetId>, Option<AssetId>, Option<AssetId>, Option<AssetId>, Option<AssetId>);

impl ComingLook {
    /// Asks for the grid, sky, foliage and far trees a zone's presentation names and the water it draws, at
    /// `priority`, and names its reflection probes.
    fn ask(
        server: &mut AssetServer,
        (grid, sky, reflections, foliage, far_trees): LookNames,
        water: (&[DrawnWater], Option<(ZoneSea, SeaDraw)>),
        twin: Vec<TwinWater>,
        priority: LoadPriority,
    ) -> Result<Self, String> {
        let grid = grid.map(|grid| server.load_with(grid, priority)).transpose();
        let sky = sky.map(|sky| server.load_with(sky, priority)).transpose();
        let foliage = foliage.map(|foliage| server.load_with(foliage, priority)).transpose();
        // Decoration, as an impostor atlas is (`ask_atlases`): one in no mounted pack is warned of, and the zone
        // arrives drawing no tree past its cells.
        let far_trees = far_trees.and_then(|far| {
            server
                .load_with(far, priority)
                .inspect_err(|error| {
                    tracing::warn!(target: LOG_TARGET, %error, "a coming zone's far trees can't be asked for");
                })
                .ok()
        });
        Ok(Self {
            grid: grid.map_err(|error| error.to_string())?,
            sky: sky.map_err(|error| error.to_string())?,
            reflections,
            water: ComingWater::ask(server, water, twin, priority)?,
            terrain: None,
            foliage: foliage.map_err(|error| error.to_string())?,
            foliage_meshes: Vec::new(),
            foliage_atlases: None,
            far_trees,
            ground: GroundBuild::default(),
            read: None,
            draws: PipelineInventory::default(),
            ready: false,
        })
    }

    /// Whether it's all in yet, or why it can't come.
    fn follow(&mut self, server: &mut AssetServer, priority: LoadPriority) -> Result<(), String> {
        let grid = self.grid.as_ref().map_or(LoadState::Ready, |grid| server.state(grid));
        let sky = self.sky.as_ref().map_or(LoadState::Ready, |sky| server.state(sky));
        if let Some(LoadState::Failed(error)) = self.terrain.as_ref().map(|terrain| terrain.state(server)) {
            return Err(format!("its terrain didn't load: {error}"));
        }
        // Its terrain in, and the layers its footsteps read built from it, if it names any (M6 W13c).
        let terrain = match &self.terrain {
            None => true,
            Some(terrain) => terrain.state(server) == LoadState::Ready && self.ground.follow(terrain, server),
        };
        let foliage = self.foliage.as_ref().map_or(LoadState::Ready, |foliage| server.state(foliage));
        match (grid, sky, foliage) {
            (LoadState::Failed(error), _, _) => Err(format!("its probe grid didn't load: {error}")),
            (_, LoadState::Failed(error), _) => Err(format!("its sky material didn't load: {error}")),
            (_, _, LoadState::Failed(error)) => Err(format!("its foliage didn't load: {error}")),
            (LoadState::Ready, LoadState::Ready, LoadState::Ready) if terrain => {
                if self.foliage_meshes.is_empty()
                    && let Some(meshes) =
                        self.foliage.as_ref().and_then(|foliage| ask_kind_meshes(server, foliage, priority))
                {
                    self.foliage_meshes = meshes?;
                }
                for mesh in &self.foliage_meshes {
                    match server.state(mesh) {
                        LoadState::Failed(error) => {
                            return Err(format!("its foliage's meshes didn't load: {error}"));
                        }
                        LoadState::Ready => {}
                        _ => return Ok(()),
                    }
                }
                // Asked for once: one that isn't in any pack is warned of then, and one that fails draws its kind's
                // coarsest level.
                if self.foliage_atlases.is_none() {
                    self.foliage_atlases =
                        self.foliage.as_ref().and_then(|foliage| ask_atlases(server, foliage, priority));
                }
                let atlases = self.foliage_atlases.as_deref().unwrap_or_default();
                if atlases.iter().any(|atlas| matches!(server.state(atlas), LoadState::Loading)) {
                    return Ok(());
                }
                let far = self.far_trees.as_ref().map(|far| server.state(far));
                if matches!(far, Some(LoadState::Loading)) {
                    return Ok(());
                }
                self.ready = self.water.follow(server)?;
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

impl NextZone {
    /// A new cook needs a fresh look, warm-up, and entrance, even after the near cells were ready.
    fn follow_revision(&mut self, content: &mut Content) {
        let zone = match &self.coming {
            Coming::Reading(zone, _) => zone,
            Coming::Near(streamer) => streamer.zone(),
            _ => return,
        };
        if content.version_of(zone) != self.version {
            self.coming = Coming::Zone(zone.clone());
            self.look = ComingLook::default();
            self.focus = None;
            self.strikes = false;
            content.drop_zone_prewarm(&self.target.pack);
        }
    }

    /// Streams it as `settings` say from now on: a streamer already built with others (a tier changed since it was
    /// asked for) is built again at its pace, its cells asked for again before it's ready.
    fn restream(&mut self, arrive: u64, settings: StreamSettings) {
        if self.target.arrive != arrive {
            self.target.arrive = arrive;
            self.focus = None;
        }
        self.settings = settings;
        if let Coming::Near(streamer) = &mut self.coming {
            let pace = streamer.settings().budget.pace;
            let paced = StreamSettings { budget: StreamBudget { pace, ..settings.budget }, ..settings };
            if self.focus.is_none() || streamer.settings() != paced {
                **streamer = Streamer::new(streamer.zone().clone(), paced);
            }
        }
    }

    /// A frame of it. With `tool_weather`, its own weather never draws ([`Scene::set_weather`]). `carried` says
    /// whether the weather a trip brings beside the zone's own may wet it (M6 Y2) or let rain or snow fall
    /// (M6 W6), given whether the zone names a plan: an override the trip keeps, and the stage's own plan,
    /// which a zone naming none gives back.
    /// Its placed effects are found in the world's `library`.
    fn advance(
        &mut self,
        content: &mut Content,
        tool_weather: bool,
        carried: &dyn Fn(bool) -> Carried,
        (library, on): (&sapphire_vfx::EffectLibrary, EffectsOn),
    ) {
        let pack = self.target.pack.as_str();
        match &self.coming {
            Coming::Mounting { asked } => {
                let (server, _) = content.streaming_parts();
                match server.mount_state(pack) {
                    MountState::Mounted => {
                        // The zone before its pipelines: which constants they're built with is the zone's to say
                        // (M6 Z1c), and neither it nor its colliders draw.
                        self.coming = match server.load_with(self.target.zone, self.priority()) {
                            Ok(zone) => Coming::Zone(zone),
                            Err(error) => Coming::Failed(error.to_string()),
                        };
                    }
                    MountState::Mounting => self.coming = Coming::Mounting { asked: true },
                    MountState::Failed(error) if *asked => self.coming = Coming::Failed(error.to_string()),
                    MountState::Unmounted | MountState::Failed(_) => {
                        self.coming = match server.mount(pack) {
                            Ok(()) => Coming::Mounting { asked: true },
                            Err(error) => Coming::Failed(error.to_string()),
                        };
                    }
                }
            }
            Coming::Zone(zone) => {
                let (server, _) = content.streaming_parts();
                match server.state(zone) {
                    LoadState::Ready => {
                        // Its day, rigs, weather's states and atmosphere volumes' looks are text, parsed on a
                        // job: nothing loads on the frame's thread.
                        let presentation = &server.get(zone).expect("the zone is ready").presentation;
                        let day = presentation.day.as_ref().map(|text| text.as_str().to_owned());
                        let rigs = presentation.rigs.as_ref().map(|text| text.as_str().to_owned());
                        let weather = presentation.weather_plan.as_ref().map(|plan| plan.to_native());
                        let atmosphere = presentation.atmosphere.to_native();
                        let (sender, receiver) = mpsc::sync_channel(1);
                        sapphire_jobs::spawn_async(move || {
                            let texts = LookTexts {
                                day: day.as_deref(),
                                rigs: rigs.as_deref(),
                                weather: weather.as_ref(),
                                atmosphere: &atmosphere,
                            };
                            let _ = sender.send(parse_look(texts));
                        });
                        self.version = server.generation(zone);
                        self.coming = Coming::Reading(zone.clone(), receiver);
                    }
                    LoadState::Failed(error) => self.coming = Coming::Failed(error.to_string()),
                    LoadState::Loading => {}
                }
            }
            Coming::Reading(zone, parsed) => {
                let parsed = match parsed.try_recv() {
                    Ok(parsed) => parsed,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => Err("its read stopped".to_owned()),
                };
                let (reflects, grids) = (content.reflects_probes(), content.uses_probe_grids());
                let draws_water = content.draws_water();
                let draws_fog_volumes = content.draws_fog_volumes();
                let content_sea = content.sea_draw().filter(|_| draws_water);
                let ground = content.zone_ground();
                let cooked = content.read(zone).expect("the zone is ready");
                let carried = carried(cooked.presentation.weather_plan.is_some());
                let air = reach(&cooked.presentation, parsed.as_ref().ok(), tool_weather, carried);
                let draws = content.zone_draws(pack, cooked, air);
                // And what its arrival or its weather may start among the world's effects, by the rule a load
                // declares them by (`EffectPipelines::zone_starts`, M6 Z1c), so the first of each after the arrival
                // builds nothing. Its warm-up builds them; what it keeps declared for a renderer made after the
                // arrival is its draws alone, as a load's, the stage's own declaring the rest by its weather then.
                let twin = twin_water(cooked);
                let placed = EffectPipelines::placed(&cooked.presentation, library);
                let starts = ZoneStarts {
                    strikes: air.strikes,
                    chills: air.chills,
                    water: draws_water && !twin.is_empty(),
                };
                let mut warmed = draws.clone();
                EffectPipelines::zone_starts(placed, starts, on, library).declare(&mut warmed);
                self.strikes = air.strikes;
                let (server, _) = content.streaming_parts();
                let cooked = server.get(zone).expect("the zone is ready");
                let presentation = &cooked.presentation;
                let reflections = presentation.reflections.as_ref().copied().filter(|_| reflects);
                let probes = presentation.probes.as_ref().copied().filter(|_| grids);
                let foliage = presentation.foliage.as_ref().map(|foliage| foliage.foliage);
                let far_trees = presentation.far_trees.as_ref().copied();
                let names = (probes, presentation.sky.as_ref().copied(), reflections, foliage, far_trees);
                let water = if draws_water { drawn_water(cooked) } else { Vec::new() };
                // Its sea (M6 H1b), through the grid or as the probe's plane.
                let sea = content_sea.and_then(|draw| zone_sea(cooked).zip(Some(draw)));
                // Its day and rigs read before it's ready, so a look that doesn't read fails the trip
                // before the arrival switches anything (Z3 review F4).
                let read = parsed
                    .map(|parsed| {
                        ZoneLook::with_air(presentation, parsed).keeping_fog_volumes(draws_fog_volumes)
                    })
                    .map_err(|error| format!("its look: {error}"));
                let priority = self.priority();
                let terrain = match ground {
                    ZoneGround::Terrain => ZoneTerrain::ask(server, zone, priority),
                    ZoneGround::Meshes => Ok(None),
                };
                self.coming = match read.and_then(|read| {
                    let terrain = terrain?;
                    ComingLook::ask(server, names, (&water, sea), twin, priority).map(|look| ComingLook {
                        read: Some(read),
                        terrain,
                        draws,
                        ..look
                    })
                }) {
                    Ok(look) => {
                        self.look = look;
                        let streamer = Streamer::new(zone.clone(), content.paced(self.settings));
                        Coming::Near(Box::new(streamer))
                    }
                    Err(error) => Coming::Failed(error),
                };
                if matches!(self.coming, Coming::Near(_)) {
                    content.queue_zone_prewarm(pack, warmed);
                }
            }
            Coming::Near(_) | Coming::Failed(_) => {}
        }
        if let Coming::Near(streamer) = &mut self.coming {
            // No mesh of it is asked for before what it draws through is built.
            if content.prewarms_pack(pack) {
                return;
            }
            let following = {
                let (server, _) = content.streaming_parts();
                let focus =
                    self.focus.get_or_insert_with(|| arrival(server, streamer.zone(), self.target.arrive));
                streamer.prefetch(*focus, server, self.hurried);
                self.look.follow(server, self.priority())
            };
            if let Err(error) = following.and_then(|()| {
                if self.look.ready { content.check_field_meshes(&self.look.foliage_meshes) } else { Ok(()) }
            }) {
                self.fail_look(error, content);
            }
        }
    }

    /// Keep only the reason for failure until the next request. A failed look cannot arrive.
    fn fail_look(&mut self, error: String, content: &mut Content) {
        self.coming = Coming::Failed(error);
        self.look = ComingLook::default();
        self.strikes = false;
        content.drop_zone_prewarm(&self.target.pack);
    }

    /// Whether it's ready to arrive in: the meshes around where it's arrived at, its grid and its sky in.
    fn is_ready(&self) -> bool {
        matches!(&self.coming, Coming::Near(streamer) if streamer.near_is_loaded()) && self.look.ready
    }

    fn priority(&self) -> LoadPriority {
        if self.hurried { LoadPriority::Critical } else { LoadPriority::Prefetch }
    }

    /// Lets go of what it holds, and of its pack.
    fn drop_with_pack(self, content: &mut Content) {
        let Self { target, coming, look, .. } = self;
        drop((coming, look));
        content.drop_zone_prewarm(&target.pack);
        let (server, _) = content.streaming_parts();
        server.update();
        if let Err(error) = server.unmount(&target.pack) {
            tracing::warn!(target: LOG_TARGET, %error, pack = target.pack, "a zone that wasn't needed stays mounted");
        }
    }
}

/// A place to stand written `x,y,z,yaw`, in the zone's space and degrees, for a shot no spawner stands at (a
/// reflection probe's room, M5 L3), or `None` for anything else.
fn standing_place(at: &str) -> Option<(Vec3, f32)> {
    let mut numbers =
        at.split(',').map(|number| number.trim().parse::<f32>().ok().filter(|number| number.is_finite()));
    let place = [numbers.next()??, numbers.next()??, numbers.next()??, numbers.next()??];
    numbers.next().is_none().then(|| (Vec3::new(place[0], place[1], place[2]), place[3].to_radians()))
}

/// Where spawner or checkpoint `id` of `zone` stands: the zone's origin for one it hasn't got, as a cook holds
/// an exit to it.
fn arrival(server: &AssetServer, zone: &Handle<Zone>, id: u64) -> [f32; 3] {
    let simulation = &server.get(zone).expect("the zone is ready").simulation;
    let spawner = simulation.spawners.iter().find(|spawner| spawner.id.to_native() == id);
    let checkpoint = || simulation.checkpoints.iter().find(|checkpoint| checkpoint.id.to_native() == id);
    spawner
        .map(|spawner| spawner.position())
        .or_else(|| checkpoint().map(|checkpoint| checkpoint.position()))
        .unwrap_or([0.0; 3])
}

impl ZoneStage {
    /// Opens the zone `id`, whose source's stem is `stem`, with its first focus at `focus` in its own
    /// space and what's near that on `renderer`: the load screen's half. Its cells appear on the frame
    /// after this, all at once, when a scene given it first follows the content.
    pub fn open(
        content: &mut Content,
        id: AssetId,
        stem: &str,
        focus: Vec3,
        settings: StreamSettings,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Self, AppInitError> {
        profiling::scope!("ZoneStage::open");
        let pack = sapphire_zone::pack_name(stem);
        let streamer = content.open_zone(id, &pack, focus.to_array(), settings, renderer, gpu)?;
        Ok(Self { streamer, pack, stand: focus, held_focus: None, streamed_focus: None })
    }

    /// As [`Self::open`], with the zone lying where its document says, since its probe grid and what the
    /// simulation reads of it are in the zone's space.
    pub fn open_in_place(
        content: &mut Content,
        id: AssetId,
        stem: &str,
        focus: Vec3,
        settings: StreamSettings,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Self, AppInitError> {
        Ok(Self { stand: Vec3::ZERO, ..Self::open(content, id, stem, focus, settings, renderer, gpu)? })
    }
}

/// What a zone says it looks like, read from its presentation (M5 M6): what [`Scene`] takes as it opens and as a
/// trip arrives in it. Its probe grid and its sky material are assets, which the content holds.
#[derive(Default)]
pub struct ZoneLook {
    day: Option<TodTimeline>,
    rigs: Option<LightRigLibrary>,
    wind: Option<Wind>,
    weather: Option<Weather>,
    fog: Option<ZoneFog>,
    /// Its air lit in froxels, if it is (M6 V14a).
    froxels: Option<ZoneFroxels>,
    /// Where its sound takes a reverb (M6 U5).
    rooms: Arc<[Room]>,
    /// Its weather's states and plan (M6 W8a).
    weather_plan: Option<WeatherSetup>,
    /// Its atmosphere volumes (M6 V1), in the zone's space, by ascending ID.
    volumes: Vec<TodVolume>,
    /// Its wind volumes (M6 Y1b), in the zone's space, by ascending ID.
    wind_volumes: Vec<WindVolume>,
    /// Its fog volumes (M6 V2), in the zone's space, by ascending ID.
    fog_volumes: Vec<PlacedFogVolume>,
    /// Its ambience (M6 U7), in the zone's space.
    sounds: Arc<CookedZoneSounds>,
    /// The effects it places (M6 N9) and its ambience plays (M6 V9), each name once: what its pipelines are found
    /// by, in the world's library.
    effects: Vec<String>,
    /// Its ambience (M6 V9): its kinds of mote and the volumes naming them, in the zone's space.
    ambience: ZoneAmbience,
    /// Whether any kind of its ground takes a print (M6 V7).
    prints: bool,
}

impl ZoneLook {
    /// Reads `presentation`'s: its day must be complete, as a stage's must, and its rigs a valid library. A cook
    /// checked the day and its volumes' looks; the rigs only by their type (a content test reads the shipped
    /// zones'), so a zone coming reads its look before it's ready, and can't come if it doesn't read (Z3 review
    /// F4). A zone coming parses its day, rigs, weather plan and volumes' looks on a job instead ([`parse_look`]).
    pub fn read(presentation: &ArchivedZonePresentation) -> Result<Self, String> {
        let weather = presentation.weather_plan.as_ref().map(|plan| plan.to_native());
        let atmosphere = presentation.atmosphere.to_native();
        let parsed = parse_look(LookTexts {
            day: presentation.day.as_ref().map(|text| text.as_str()),
            rigs: presentation.rigs.as_ref().map(|text| text.as_str()),
            weather: weather.as_ref(),
            atmosphere: &atmosphere,
        })?;
        Ok(Self::with_air(presentation, parsed))
    }

    /// Itself, or without its fog volumes unless `keep` (M6 V2: a stage that draws none,
    /// `Content::without_fog_volumes`).
    #[must_use]
    pub(crate) fn keeping_fog_volumes(mut self, keep: bool) -> Self {
        if !keep {
            self.fog_volumes.clear();
        }
        self
    }

    /// Its day, rigs, weather plan and volumes, `parsed`, with `presentation`'s wind, weather and fog, which are
    /// plain numbers.
    fn with_air(presentation: &ArchivedZonePresentation, parsed: ParsedLook) -> Self {
        let ParsedLook { day, rigs, weather: weather_plan, volumes } = parsed;
        let wind = presentation.wind.as_ref().map(|wind| {
            let wind = wind.to_native();
            Wind { direction: Vec3::from(wind.direction), strength: wind.strength, gustiness: wind.gustiness }
        });
        let weather = presentation.weather.as_ref().map(|weather| {
            let weather = weather.to_native();
            Weather { wetness: weather.wetness, puddles: weather.puddles, ..Weather::DRY }
        });
        let fog = presentation.fog.as_ref().map(|fog| fog.to_native());
        let (rooms, wind_volumes) = (rooms_of(presentation), wind_volumes_of(presentation));
        let sounds = Arc::new(presentation.sounds.to_native());
        let ambience = ZoneAmbience::of(&presentation.ambience, &presentation.atmosphere);
        let mut effects: Vec<String> = placed_and_ambient(presentation).map(str::to_owned).collect();
        effects.sort_unstable();
        effects.dedup();
        let fog_volumes = presentation
            .fog_volumes
            .iter()
            .map(|volume| PlacedFogVolume::from_zone(&volume.to_native()))
            .collect();
        Self {
            day,
            rigs,
            wind,
            weather,
            fog,
            froxels: presentation.froxels.as_ref().map(|air| air.to_native()),
            rooms,
            weather_plan,
            volumes,
            wind_volumes,
            fog_volumes,
            sounds,
            effects,
            ambience,
            prints: takes_prints(presentation),
        }
    }
}

/// The print a foot leaves where it lands on `presentation`'s terrain (M6 V7), as a footstep hears the ground there
/// (M6 W13b): the kind its surfaces name for the layer `layers` say is under the foot, or the terrain's one kind
/// where they name none; none on a kind that takes none. `None` for a zone naming no kinds. What the zone walk's
/// character prints with.
pub(super) fn terrain_prints<'a>(
    presentation: &ArchivedZonePresentation,
    layers: Option<&'a sapphire_zone::GroundLayers>,
) -> Option<impl Fn(Vec3) -> Option<Print> + 'a> {
    // No collider names: every ID is the terrain's, so its kind (or its layer's) is the one asked for.
    let map = SurfaceMap::new(presentation.surfaces.as_ref()?, std::iter::empty());
    Some(move |at: Vec3| map.ground_on(0, || layers?.layer_at(at.x, at.z))?.print)
}

/// Whether any kind of `presentation`'s ground takes a print (M6 V7): what its footprints are declared by.
pub(crate) fn takes_prints(presentation: &ArchivedZonePresentation) -> bool {
    presentation
        .surfaces
        .as_ref()
        .is_some_and(|surfaces| surfaces.kinds.iter().any(|kind| kind.print.is_some()))
}

/// A zone's wind volumes as the wind field takes them (M6 Y1b), in its space, by ascending ID: each kind through
/// the field's own constructor, so a placed volume is the one the field's code would build at its place.
fn wind_volumes_of(presentation: &ArchivedZonePresentation) -> Vec<WindVolume> {
    presentation
        .wind_volumes
        .iter()
        .map(|volume| {
            let (center, radius) = (Vec3::from(volume.position()), volume.radius.to_native());
            let placed = match volume.kind.to_native() {
                WindKind::Directional { velocity } => {
                    WindVolume::directional(center, radius, Vec3::from(velocity))
                }
                WindKind::Vortex { axis, speed, inflow } => {
                    WindVolume::vortex(center, radius, Vec3::from(axis), speed, inflow)
                }
                WindKind::Burst { speed } => WindVolume::burst(center, radius, speed),
            };
            placed.with_falloff(volume.falloff.to_native())
        })
        .collect()
}

/// A zone's rooms as the mixer takes them (M6 U5), in its space.
fn rooms_of(presentation: &ArchivedZonePresentation) -> Arc<[Room]> {
    presentation
        .rooms
        .iter()
        .map(|room| Room {
            position: Vec3::from(room.position()),
            shape: match room.volume.to_native() {
                CookedVolume::Box { half_extents } => {
                    RoomShape::Box { half_extents: Vec3::from(half_extents) }
                }
                CookedVolume::Sphere { radius } => RoomShape::Sphere { radius },
            },
            priority: room.priority,
            reverb: Name::new(room.reverb.as_str()),
            outdoor: room.outdoor,
            fade: room.fade.to_native(),
        })
        .collect()
}

/// A zone's texts that [`parse_look`] reads: its `day` and `rigs`, its weather plan and its atmosphere volumes'
/// looks.
struct LookTexts<'a> {
    day: Option<&'a str>,
    rigs: Option<&'a str>,
    weather: Option<&'a CookedWeatherPlan>,
    atmosphere: &'a CookedAtmosphere,
}

/// A zone's day, rigs, weather plan and atmosphere volumes, parsed on a job.
struct ParsedLook {
    day: Option<TodTimeline>,
    rigs: Option<LightRigLibrary>,
    weather: Option<WeatherSetup>,
    volumes: Vec<TodVolume>,
}

/// Parses a zone's `day` and `rigs` texts, its weather plan's states and its atmosphere volumes' looks: its day
/// must be complete, as a stage's must, its rigs a valid library, its plan's names its states' (M6 W8a) and each
/// look a day, whole or partial, which is parsed once however many volumes name it (M6 V1). Building them from
/// text is a load (exit test 2's count, `LoadWork::Build`), which a zone coming does on a job.
fn parse_look(texts: LookTexts<'_>) -> Result<ParsedLook, String> {
    let LookTexts { day, rigs, weather, atmosphere } = texts;
    if day.is_some() || rigs.is_some() || weather.is_some() || !atmosphere.volumes.is_empty() {
        sapphire_core::frame_loads::count(sapphire_core::frame_loads::LoadWork::Build);
    }
    let day = match day.map(TodTimeline::from_ron).transpose().map_err(|error| format!("its day: {error}"))? {
        Some(day) if !day.is_complete() => {
            return Err("its day: it doesn't key every group a stage's day must".to_owned());
        }
        day => day,
    };
    let rigs = rigs.map(LightRigLibrary::from_ron).transpose();
    let rigs = rigs.map_err(|error| format!("its light rigs: {error}"))?;
    let weather = weather.map(WeatherSetup::read).transpose();
    let weather = weather.map_err(|error| format!("its weather: {error}"))?;
    Ok(ParsedLook { day, rigs, weather, volumes: volumes_of(atmosphere)? })
}

/// A zone's atmosphere volumes as time of day takes them (M6 V1), each look parsed once and shared by the volumes
/// naming it, or which volume's look doesn't read.
fn volumes_of(atmosphere: &CookedAtmosphere) -> Result<Vec<TodVolume>, String> {
    let mut looks = Vec::with_capacity(atmosphere.looks.len());
    for (index, text) in atmosphere.looks.iter().enumerate() {
        let look = TodTimeline::from_ron(text).map_err(|error| {
            let named = atmosphere.volumes.iter().find(|volume| volume.look as usize == index);
            let name = named.map_or("", |volume| volume.name.as_str());
            format!("its volume `{name}`'s look: {error}")
        })?;
        looks.push(Arc::new(look));
    }
    // In the document's order, which time of day keeps among volumes of one priority: a rename reorders none.
    let mut volumes: Vec<_> = atmosphere.volumes.iter().collect();
    volumes.sort_unstable_by_key(|volume| volume.order);
    Ok(volumes
        .into_iter()
        .map(|volume| TodVolume::from_zone(volume, Arc::clone(&looks[volume.look as usize])))
        .collect())
}

#[cfg(test)]
impl ZoneLook {
    /// A look naming `day` and `rigs`, and no air.
    pub(crate) fn of(day: Option<TodTimeline>, rigs: Option<LightRigLibrary>) -> Self {
        Self {
            day,
            rigs,
            wind: None,
            weather: None,
            fog: None,
            froxels: None,
            rooms: Arc::new([]),
            weather_plan: None,
            volumes: Vec::new(),
            wind_volumes: Vec::new(),
            fog_volumes: Vec::new(),
            sounds: Arc::default(),
            effects: Vec::new(),
            ambience: ZoneAmbience::default(),
            prints: false,
        }
    }
}

/// What a trip keeps of the weather beside a coming zone's own (M6 Y2, W6): whether it may wet the zone, and
/// whether it may let rain or snow fall there.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Carried {
    pub wet: bool,
    pub falls: bool,
    /// Its storm deck may draw (M6 Y4).
    pub storms: bool,
    /// A halo or an aurora may draw, or the tool's moon is in a phase (M6 V11).
    pub optics: bool,
    /// A cover may lie (M6 V5).
    pub covers: bool,
    /// Lightning may strike (M6 W8b, Z3).
    pub strikes: bool,
    /// The air may turn cold enough for breath (M6 Y7, line 51).
    pub chills: bool,
}

/// Which of the weather's questions a trip asks of the plan it keeps (`Carried`).
#[derive(Clone, Copy)]
enum Air {
    Wet,
    Falls,
    Storms,
    Optics,
    Covers,
    Strikes,
    Chills,
}

/// What a zone's weather may bring to its frames (M6 W6, Y4), read from its plan once: what a load or a trip
/// declares for it, so its first wet, rainy or stormy frame builds nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WeatherReach {
    /// It may draw wet (M5 L4): its own weather is, or a state its plan may show wets (M6 Y2), or its day keys
    /// any, or an atmosphere volume's look does (M6 V1) (`PipelineInventory::wet_surfaces`).
    pub wet: bool,
    /// Rain or snow may fall in it (M6 W6): a state its plan may show lets it (`PipelineInventory::precipitation`);
    /// the same question of the plan as its cook keeps a shelter by (`sapphire_pipeline`'s zone cook).
    pub falls: bool,
    /// Its sky may storm (M6 Y4): a state its plan may show draws a storm deck (`PipelineInventory::storm_sky`).
    pub storms: bool,
    /// Its sky may show its optics (M6 V11): a rainbow where it may go wet, a halo or an aurora a state its plan
    /// may show draws, or a moon its day or a look volume keys in a phase (`PipelineInventory::sky_optics`).
    pub optics: bool,
    /// A cover may lie in it (M6 V5): a state its plan may show lays snow, sand, ice or frost
    /// (`PipelineInventory::cover_surfaces`). A zone's fixed weather is wetness and puddles alone.
    pub covers: bool,
    /// Lightning may strike in it (M6 W8b, Z3): a state its plan may show has a rate above 0. A trip declares the
    /// bolt's pipelines by it beside the zone's own, and the stage loads the thunder while the zone comes; a load
    /// declares the bolt by the stage's weather (`Scene::declared_pipelines`), so its inventory doesn't read it.
    pub strikes: bool,
    /// The air may turn cold enough for breath in it (M6 Y7, line 51): a state its plan may show is `Cold` or
    /// `Freezing`. A trip declares the breath's pipelines by it beside the zone's own, as it does the bolt's; a load
    /// declares them by the stage's weather (`Scene::may_breathe`), so its inventory doesn't read it.
    pub chills: bool,
}

/// What a zone's weather may bring ([`WeatherReach`]): a load's or a boot's, which parses its plan, day and looks on a
/// job, the plan once.
pub(crate) fn weather_reach(presentation: &ArchivedZonePresentation) -> WeatherReach {
    let setup = presentation.weather_plan.as_ref().and_then(|plan| {
        sapphire_core::frame_loads::count(sapphire_core::frame_loads::LoadWork::Build);
        WeatherSetup::read(&plan.to_native()).ok()
    });
    let asks = |ask: fn(&WeatherSetup) -> bool| setup.as_ref().is_some_and(ask);
    // The day, parsed once if a question needs it.
    let day = std::cell::OnceCell::new();
    let day = || {
        day.get_or_init(|| {
            presentation.day.as_ref().and_then(|text| {
                sapphire_core::frame_loads::count(sapphire_core::frame_loads::LoadWork::Build);
                TodTimeline::from_ron(text.as_str()).ok()
            })
        })
        .as_ref()
    };
    // Its atmosphere volumes' looks, parsed once if a question needs them, as the day.
    let looks = std::cell::OnceCell::new();
    let looks = |ask: fn(&TodTimeline) -> bool| {
        let parsed: &Vec<TodTimeline> = looks.get_or_init(|| {
            let texts = &presentation.atmosphere.looks;
            if !texts.is_empty() {
                sapphire_core::frame_loads::count(sapphire_core::frame_loads::LoadWork::Build);
            }
            texts.iter().filter_map(|text| TodTimeline::from_ron(text.as_str()).ok()).collect()
        });
        parsed.iter().any(ask)
    };
    let wet = own_weather_wets(presentation, || asks(WeatherSetup::may_be_wet))
        || day().is_some_and(TodTimeline::may_be_wet)
        || looks(TodTimeline::may_be_wet);
    WeatherReach {
        wet,
        falls: asks(WeatherSetup::may_precipitate),
        storms: asks(WeatherSetup::may_storm),
        optics: wet
            || asks(WeatherSetup::may_show_halo_or_aurora)
            || day().is_some_and(TodTimeline::keys_a_moon_phase)
            || looks(TodTimeline::keys_a_moon_phase),
        covers: asks(WeatherSetup::may_cover),
        strikes: asks(WeatherSetup::may_strike),
        chills: asks(WeatherSetup::may_chill),
    }
}

/// [`weather_reach`] for a trip (M5 M6), from what its job `parsed` of the zone's texts, if they read, so nothing is
/// parsed on the frame's thread: with the weather the trip brings beside the zone's own (`carried`), and under
/// `tool_weather`, a tool's weather over every zone's, which is declared with the scene's, nothing of the zone's own
/// wets.
fn reach(
    presentation: &ArchivedZonePresentation,
    parsed: Option<&ParsedLook>,
    tool_weather: bool,
    carried: Carried,
) -> WeatherReach {
    let plan =
        |ask: fn(&WeatherSetup) -> bool| parsed.and_then(|look| look.weather.as_ref()).is_some_and(ask);
    // Its day, or the look of one of its atmosphere volumes.
    let day = |ask: fn(&TodTimeline) -> bool| {
        parsed.is_some_and(|look| {
            look.day.as_ref().is_some_and(ask) || look.volumes.iter().any(|volume| ask(&volume.timeline))
        })
    };
    let wet = !tool_weather
        && (own_weather_wets(presentation, || plan(WeatherSetup::may_be_wet))
            || day(TodTimeline::may_be_wet)
            || carried.wet);
    WeatherReach {
        wet,
        falls: plan(WeatherSetup::may_precipitate) || carried.falls,
        storms: plan(WeatherSetup::may_storm) || carried.storms,
        optics: wet
            || carried.wet
            || plan(WeatherSetup::may_show_halo_or_aurora)
            || carried.optics
            || day(TodTimeline::keys_a_moon_phase),
        covers: plan(WeatherSetup::may_cover) || carried.covers,
        strikes: plan(WeatherSetup::may_strike) || carried.strikes,
        chills: plan(WeatherSetup::may_chill) || carried.chills,
    }
}

/// The effects a zone places (M6 N9) and its ambience's kinds play (M6 V9), by name, a name as often as it's named.
fn placed_and_ambient(presentation: &ArchivedZonePresentation) -> impl Iterator<Item = &str> {
    let placed = presentation.effects.iter().map(|placed| placed.effect.as_str());
    placed.chain(presentation.ambience.kinds.iter().map(|kind| kind.ambience.effect.as_str()))
}

/// What a zone's placed effects draw through (M6 N9), by the effects of the world's library they name: the effects'
/// pipelines if it places any the library has, and the meshes', decals' and bends' if those have them. What the
/// stage declares while the zone's on stage and a trip warms up as the zone comes, so its first ember builds
/// nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EffectPipelines {
    /// The sprites' banded variant, if a placed effect has an emitter of quads in banded light (M6 N5), the meshes'
    /// if it has one of mesh particles (M6 N7), and its ribbon path if it has one of strips (M6 N6b).
    bands: bool,
    mesh_bands: bool,
    strip_bands: bool,
    effects: bool,
    meshes: bool,
    decals: bool,
    distortion: bool,
    stateless: bool,
}

impl EffectPipelines {
    pub(crate) fn placed(
        presentation: &ArchivedZonePresentation,
        library: &sapphire_vfx::EffectLibrary,
    ) -> Self {
        Self::of(placed_and_ambient(presentation), library)
    }

    /// Those of the effects called `names`.
    pub(crate) fn of<'a>(
        names: impl IntoIterator<Item = &'a str>,
        library: &sapphire_vfx::EffectLibrary,
    ) -> Self {
        let named = names.into_iter().filter_map(|name| library.find(name).and_then(|id| library.effect(id)));
        let banded = |emitter: &sapphire_vfx::EmitterDesc| emitter.light == sapphire_vfx::Light::Banded;
        named.fold(Self::default(), |all, effect| Self {
            bands: all.bands
                || effect.emitters.iter().any(|emitter| {
                    banded(emitter) && !emitter.render.is_mesh() && !emitter.render.is_strip()
                }),
            mesh_bands: all.mesh_bands
                || effect.emitters.iter().any(|emitter| banded(emitter) && emitter.render.is_mesh()),
            strip_bands: all.strip_bands
                || effect.emitters.iter().any(|emitter| banded(emitter) && emitter.render.is_strip()),
            effects: true,
            meshes: all.meshes
                || effect.meshes.iter().any(sapphire_vfx::MeshLayerDesc::has_color)
                || effect.emitters.iter().any(|emitter| emitter.render.is_mesh()),
            decals: all.decals || !effect.decals.is_empty(),
            distortion: all.distortion
                || effect.meshes.iter().any(|layer| layer.distortion.is_some())
                || effect.emitters.iter().any(|emitter| emitter.render.is_bend()),
            stateless: all.stateless || effect.emitters.iter().any(sapphire_vfx::EmitterDesc::is_stateless),
        })
    }

    /// What a zone on stage, or one a trip brings, may start among the world's effects (M6 Z1c's rule, line 51): its
    /// `placed` effects and its ambience's motes ([`Self::placed`]), the lightning's bolt where `starts` says its
    /// weather may strike and the world's effects play (M6 W8b, Z3), the characters' breath where it may turn cold
    /// and cold characters are on too (M6 Y7), and a swimmer's splashes where it holds water the stage draws and the
    /// wakes are on too (M6 W5). The one rule a load's declaration (`Scene::declared_pipelines`, by the stage's
    /// weather and water) and a trip's warm-up (by the zone coming's) both declare by, so a renderer made after a trip
    /// declares what one made after a load does. What its plants shed is declared apart: by name on a load and once
    /// arrived (`Scene::take_zone_sheds`), and by its having plants in a trip's draws (`Content::zone_draws`).
    pub(crate) fn zone_starts(
        placed: Self,
        starts: ZoneStarts,
        on: EffectsOn,
        library: &sapphire_vfx::EffectLibrary,
    ) -> Self {
        let world = |starts: bool| on.world && starts;
        let breaths = [breath::BREATH, breath::BREATH_FAINT];
        [
            world(starts.strikes).then(|| Self::of([BOLT_EFFECT], library)),
            world(on.cold_characters && starts.chills).then(|| Self::of(breaths, library)),
            world(on.wakes && starts.water).then(|| Self::of(crate::wakes::SPLASHES, library)),
        ]
        .into_iter()
        .flatten()
        .fold(placed, Self::with)
    }

    /// Both's.
    fn with(self, other: Self) -> Self {
        Self {
            bands: self.bands || other.bands,
            mesh_bands: self.mesh_bands || other.mesh_bands,
            strip_bands: self.strip_bands || other.strip_bands,
            effects: self.effects || other.effects,
            meshes: self.meshes || other.meshes,
            decals: self.decals || other.decals,
            distortion: self.distortion || other.distortion,
            stateless: self.stateless || other.stateless,
        }
    }

    pub(crate) fn declare(self, inventory: &mut PipelineInventory) {
        inventory.effect_bands |= self.bands;
        inventory.effect_mesh_bands |= self.mesh_bands;
        inventory.effect_strip_bands |= self.strip_bands;
        inventory.effects |= self.effects;
        inventory.effect_meshes |= self.meshes;
        inventory.decals |= self.decals;
        inventory.distortion |= self.distortion;
        inventory.stateless_effects |= self.stateless;
    }
}

/// What a zone may start among the world's effects past its placed ones (M6 Z1c, line 51), which
/// [`EffectPipelines::zone_starts`] declares by: a load's read of the stage's weather and water, a trip's of the zone
/// coming's ([`WeatherReach`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ZoneStarts {
    /// Its weather may strike (M6 W8b, Z3).
    pub strikes: bool,
    /// Its weather may turn cold enough for breath (M6 Y7).
    pub chills: bool,
    /// It holds water the stage draws, which a swimmer may splash in (M6 W5).
    pub water: bool,
}

/// The stage's switches over what a zone may start among the world's effects ([`EffectPipelines::zone_starts`]):
/// `--world-effects`, `--cold-characters` and the wakes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EffectsOn {
    pub world: bool,
    pub cold_characters: bool,
    pub wakes: bool,
}

/// Whether a zone's own weather may wet it: whether its weather `plan` may, if it has one, whose shares lie over
/// its fixed weather (m6-plan §3), or else its fixed wetness and puddles.
fn own_weather_wets(presentation: &ArchivedZonePresentation, plan: impl FnOnce() -> bool) -> bool {
    if presentation.weather_plan.is_some() {
        return plan();
    }
    presentation.weather.as_ref().is_some_and(|weather| {
        let weather = weather.to_native();
        Weather { wetness: weather.wetness, puddles: weather.puddles, ..Weather::DRY }.is_wet()
    })
}

/// What a zone's look leaves on the scene beyond its day and rigs (M5 M6), which the frame's packet takes, and
/// what the stage had before a zone's look first replaced it.
#[derive(Default)]
pub(super) struct ZoneAir {
    /// The stage's own day, rigs and wind, for a zone that names none of them. Boxed, allocated once, when a
    /// zone's look first applies, so a scene stays small enough to move on the main thread (since M6 V14a about
    /// 144 bytes under its 12 KiB with `dev` and the game crates' features: box the next field too).
    own: Option<Box<StageLook>>,
    /// Whether the day live is the zone's own, and the rigs: a save of the stage's own file then waits in
    /// [`Self::own`] rather than going live (Z3 review F5, `Scene::take_stage_day` in `dev` builds).
    zone_day: bool,
    zone_rigs: bool,
    /// The zone on stage and the version of it whose look the stage took, for a recook to take its look again
    /// ([`Scene::follow_zone_look`]).
    #[cfg(feature = "dev")]
    look_version: Option<(AssetId, u32)>,
    /// The zone's fixed weather (M5 L4), its wetness and puddles over the weather's accumulated shares
    /// (M6 Y2) unless its own weather plan's shares lie over it ([`Self::shares_lead`]), or none.
    pub(super) weather: Option<Weather>,
    /// Whether the zone on stage named no weather plan, so the stage's own came back (M6 W8a): its weather
    /// then resolves as a zone's without a plan did before Y2, its fixed weather and day over the shares.
    plan_given_back: bool,
    /// Its fog over the day's.
    fog: Option<ZoneFog>,
    /// Its air lit in froxels, if it is (M6 V14a), which the frame's packet takes unless the stage says otherwise.
    pub(super) froxels: Option<ZoneFroxels>,
    /// Its sky material on the renderer, once it's there (`Content::zone_sky_material`).
    pub(super) sky: Option<MaterialHandle>,
    /// Its rooms (M6 U5), which [`Scene::sound`] hands the mixer while a zone is on stage.
    pub(super) rooms: Arc<[Room]>,
    /// Its ambience (M6 U7), which [`Scene::sound`] hands the audio while a zone is on stage.
    pub(super) sounds: Arc<CookedZoneSounds>,
    /// Its atmosphere volumes in time of day (M6 V1), which the next zone's look takes out.
    volumes: Vec<TodVolumeId>,
    /// Its fog volumes (M6 V2), in its space, of which each frame takes the nearest.
    pub(super) fog_volumes: Vec<PlacedFogVolume>,
    /// What its placed effects draw through (M6 N9), which the stage declares.
    pub(super) effects: EffectPipelines,
    /// What its plants shed draws through (M6 G5), known as the zone is given to the stage, before its foliage is in
    /// the field and the shedding is laid (M6 N16).
    pub(super) sheds: EffectPipelines,
    /// Whether any kind of its ground takes a print (M6 V7), so the stage declares the footprints' pipeline.
    pub(super) prints: bool,
    /// The tool's weather plan over any zone's and the stage's own (M6 Y9, [`Scene::set_tool_weather_plan`]), and the
    /// states and plan it lies over, which a zone's arrival or the stage's own plan replaces beneath it and which come
    /// back once it goes. Boxed, as only a tool lays one (`a_scene_is_small_enough_to_move_on_the_main_thread`).
    pub(super) tool_plan: Option<Box<(WeatherSetup, Beneath)>>,
}

/// The states and plan the tool's plan lies over (M6 Y9): what comes back when it goes.
pub(super) type Beneath = (Arc<WeatherDocument>, Option<WeatherPlan>);

/// What the stage looked like before a zone's: see [`ZoneAir::own`].
struct StageLook {
    day: TodTimeline,
    rigs: LightRigLibrary,
    wind: Wind,
    /// Its weather's states and plan (M6 W8a), which a zone with no plan gives back.
    weather: (Arc<WeatherDocument>, Option<WeatherPlan>),
}

impl ZoneAir {
    /// Whether the weather's accumulated shares lie over the day's keyed weather and the zone's fixed weather
    /// (M6 Y2, m6-plan §3): while a weather plan is live, the zone's own or, with no zone's look on, the
    /// stage's, or the tool's over them (M6 Y9). A zone that names none resolves as before: its fixed weather and
    /// day over the shares.
    pub(super) fn shares_lead(&self, system: &WeatherSystem) -> bool {
        system.plan().is_some() && (!self.plan_given_back || self.tool_plan.is_some())
    }

    /// Keeps `document` and `plan` as the stage's own weather, which a zone with no plan gives back: once a
    /// zone's look is on, [`Scene::set_weather_plan`] is the stage's from then on, as its day is.
    pub(super) fn keep_weather(&mut self, document: &Arc<WeatherDocument>, plan: Option<&WeatherPlan>) {
        if let Some(own) = &mut self.own {
            own.weather = (Arc::clone(document), plan.cloned());
        }
    }

    /// Writes the frame's weather and the zone's fog over the day's into `packet`, after time of day has written
    /// it, the zone's origin lying at `origin` in the world's height; and its sky in place of the app's `sky`.
    ///
    /// The weather is the look's `keyed` weather over the weather's accumulated `shares` (M6 Y2). While a weather
    /// plan is live (`planned`, m6-plan §3), the shares lie over the day's keyed weather and the zone's fixed
    /// weather, which time of day has cleared and this leaves out, and `keyed` is the volumes' and a cutscene's
    /// alone. With none, as before Y2: the zone's fixed wetness and puddles, if it has them, over the shares,
    /// under the day's `keyed` weather (M5 L4).
    pub(super) fn write(
        &self,
        packet: &mut FramePacket,
        sky: Option<MaterialHandle>,
        origin: f32,
        keyed: KeyedWeather,
        (shares, planned): (Weather, bool),
    ) {
        let zone = match self.weather {
            Some(fixed) if !planned => Weather { wetness: fixed.wetness, puddles: fixed.puddles, ..shares },
            _ => shares,
        };
        packet.weather = keyed.over(zone);
        packet.sky_material = self.sky.or(sky);
        if let Some(zone) = self.fog {
            thicken(&mut packet.fog, zone, origin);
        }
    }
}

/// `fog`, the day's, as zone `zone` has it: each layer's density times the zone's, and the height fog on the
/// zone's floor, which lies at `origin` + its base in the world.
fn thicken(fog: &mut Fog, zone: ZoneFog, origin: f32) {
    fog.near.density *= zone.density;
    fog.far.density *= zone.density;
    fog.height.density *= zone.density;
    if let Some(base) = zone.height_base {
        fog.height.base = origin + base;
    }
}

/// A zone half stood ([`Scene::begin_stand_in_zone`], [`Scene::begin_town_zone`]): the zone, by its stem, and
/// where the character stands.
pub struct ZoneStanding {
    walk: Option<ZoneWalk>,
    zone: Handle<Zone>,
    stem: String,
    position: Vec3,
    settings: StreamSettings,
}

/// How the zone stage stands and moves its character (`--zone`, M3 C1).
pub struct ZoneShow<'a> {
    /// The zone, by its source's stem.
    pub stem: &'a str,
    /// The spawner the character starts at, by its name.
    pub at: &'a str,
    /// A camera rail by name and a finite, nonnegative speed in metres per second. Zero holds its start.
    pub walk: Option<(&'a str, f32)>,
    pub settings: StreamSettings,
    pub pose: RenderPose,
    pub figure: Figure,
}

/// The character walking a zone's rail, with the camera behind it: a walk through the streaming with no
/// simulation in it.
pub(super) struct ZoneWalk {
    points: Vec<Vec3>,
    /// The leg it's on, and how far along that it is, in metres.
    leg: usize,
    along: f32,
    metres_per_step: f32,
    /// Its steps' prints on the zone's ground (M6 V7), each with how far along the rail it lies, read once its
    /// terrain's tiles are in ([`Scene::light_zone`], [`footprints::walk_footfalls`]): none on ground that takes
    /// none. The character is posed by no graph, so has no footsteps of its own.
    footfalls: Vec<(f32, Footfall)>,
    /// The first of them not yet offered.
    next_footfall: usize,
}

/// Lamps with beams and camps' embers along a zone walk (M6 V17, the sandbox's `--walk-camps on`): the nature zone's
/// walk lamps and embers (M6 V10, N10) as a stated dev placement on any walk, for draws after the resolve where a zone
/// places none.
#[derive(Debug, Default)]
pub(super) struct WalkCamps {
    /// Each camp's lamp, place and embers while it burns, once laid.
    embers: Vec<(Entity, Vec3, Option<sapphire_vfx::EffectHandle>)>,
}

impl WalkCamps {
    /// How far apart they stand along the rail, how far to its left a lamp hangs and how high, and how far to its
    /// right a camp burns, in metres.
    const SPACING: f32 = 20.0;
    const LAMP_SIDE: f32 = 2.0;
    const LAMP_HEIGHT: f32 = 4.5;
    const CAMP_SIDE: f32 = 2.5;
    /// The lamps' outer angle, their beams' too.
    const OUTER_DEGREES: f32 = 40.0;
    /// How near the walker a camp burns, in metres: the next two ahead and the last two passed, so a tier's few world
    /// particles are in view rather than shared out along the whole rail (Mobile-Low has 256).
    const BURNS_WITHIN: f32 = 45.0;

    /// Each lamp's light and each camp's place along a rail's `points`, from its start.
    fn along(points: &[Vec3]) -> impl Iterator<Item = (Vec3, Vec3)> {
        // How far along the leg in hand the next one stands.
        let mut next = 0.0;
        points.windows(2).flat_map(move |leg| {
            let (length, from) = (leg[0].distance(leg[1]), next);
            let count = if length > from { ((length - from) / Self::SPACING).ceil() as u32 } else { 0 };
            next = from + count as f32 * Self::SPACING - length;
            let along = (leg[1] - leg[0]).normalize_or_zero();
            let left = Vec3::Y.cross(along).normalize_or_zero();
            let start = leg[0];
            (0..count).map(move |at| {
                let on_rail = start + along * (from + at as f32 * Self::SPACING);
                let lamp = on_rail + left * Self::LAMP_SIDE + Vec3::Y * Self::LAMP_HEIGHT;
                (lamp, on_rail - left * Self::CAMP_SIDE)
            })
        })
    }
}

impl ZoneWalk {
    fn new(points: Vec<Vec3>, metres_per_step: f32, footfalls: Vec<(f32, Footfall)>) -> Self {
        Self { points, leg: 0, along: 0.0, metres_per_step, footfalls, next_footfall: 0 }
    }

    /// A walk along `presentation`'s spline `name` at `metres_per_second`, its prints not yet read.
    fn of(
        presentation: &ArchivedZonePresentation,
        name: &str,
        metres_per_second: f32,
    ) -> Result<Self, String> {
        if !metres_per_second.is_finite() || metres_per_second < 0.0 {
            return Err(format!("walk speed must be finite and nonnegative, got {metres_per_second}"));
        }
        let spline = presentation
            .splines
            .iter()
            .find(|spline| spline.name.as_str() == name)
            .ok_or_else(|| format!("no spline {name:?}"))?;
        let points: Vec<Vec3> = (0..spline.points.len()).map(|at| Vec3::from(spline.point(at))).collect();
        Ok(Self::new(points, metres_per_second / sapphire_time::TICK_HZ as f32, Vec::new()))
    }

    /// Takes `fresh`, its footfalls read again (M6 W14c: a live terrain push), for those still to come: the ones
    /// already offered stay as they were.
    #[cfg(feature = "dev")]
    fn take_footfalls_to_come(&mut self, fresh: Vec<(f32, Footfall)>) {
        self.footfalls.truncate(self.next_footfall);
        let offered = self.footfalls.last().map(|(along, _)| *along);
        self.footfalls
            .extend(fresh.into_iter().filter(|(along, _)| offered.is_none_or(|offered| *along > offered)));
    }

    /// The footfalls it's walked past since last asked.
    fn footfalls_passed(&mut self) -> &[(f32, Footfall)] {
        let walked = self.walked();
        let from = self.next_footfall;
        let passed = self.footfalls[from..].iter().take_while(|(along, _)| *along <= walked).count();
        self.next_footfall = from + passed;
        &self.footfalls[from..self.next_footfall]
    }

    /// How far along the rail it's walked, in metres.
    fn walked(&self) -> f32 {
        let legs = self.points.windows(2).take(self.leg);
        legs.map(|leg| leg[0].distance(leg[1])).sum::<f32>() + self.along
    }

    /// Moves on a step, and says where that's reached and which way it's facing. It stops at the rail's end.
    fn advance(&mut self) -> Option<(Vec3, Vec3)> {
        let mut left = self.metres_per_step;
        let mut endpoint = None;
        while let Some(&[from, to]) = self.points.get(self.leg..self.leg + 2) {
            let length = from.distance(to);
            if self.along + left < length {
                self.along += left;
                let direction = (to - from) / length;
                return Some((from + direction * self.along, direction));
            }
            if length > 0.0 {
                endpoint = Some((to, (to - from) / length));
            }
            left = (left - (length - self.along)).max(0.0);
            self.along = 0.0;
            self.leg += 1;
        }
        // Offer the last point and its prints once, even through repeated points at the end.
        endpoint
    }
}

impl Scene {
    /// Draws an already opened `zone` from the next frame on, moved so its opening focus is at
    /// the origin. Replacing a zone removes its entities and releases its pack; reopening the
    /// same pack keeps it mounted for the new streamer's preloaded dependencies.
    ///
    /// Open the replacement successfully before calling this. An unmount failure leaves the
    /// prior scene intact.
    pub fn open_zone(&mut self, zone: ZoneStage, content: &mut Content) -> Result<(), MountError> {
        let (server, _, _, field) = content.zone_streaming_parts();
        if let Some(previous) = &self.zone
            && previous.pack != zone.pack
            && server.is_mounted(&previous.pack)
        {
            server.unmount(&previous.pack)?;
        }
        self.end_groups();
        if let Some(previous) = self.zone.take() {
            self.leave_ambient();
            let effects = &mut self.world_effects;
            let world = self.ecs.world_mut();
            let mut host = Host {
                zone: previous.streamer.zone().id(),
                world,
                effects,
                field,
                find: &|_| None,
                to_world: Mat4::IDENTITY,
                undrawn: &[],
            };
            previous.streamer.close(&mut host);
            server.update();
        }
        // The layers held are the zone on stage's (M6 W13c): a fight in a zone gives the new one's after this; a
        // town arena's ground, held before its zone opens, has none.
        self.end_zone_walk();
        self.ground_layers = None;
        self.zone = Some(zone);
        // Whether it holds water a swimmer may splash in (M6 W5), for what the stage declares before its first
        // frame, when the twin hasn't its bodies yet; and whether its water draws at all (`--water off` draws none,
        // though the twin holds its bodies), so nothing marks water that isn't drawn.
        self.wakes.water_drawn = content.draws_water();
        // Who was followed where means nothing in another zone (M6 H6b): each starts afresh.
        self.wakes.forget();
        self.wakes.zone_water = self.wakes.water_drawn && content.holds_zone_water();
        self.take_zone_sheds(content);
        Ok(())
    }

    /// Takes what the zone on stage's plants shed draws through (M6 N16), for [`Self::declared_pipelines`].
    pub(super) fn take_zone_sheds(&mut self, content: &Content) {
        self.zone_air.sheds = EffectPipelines::of(content.zone_sheds(), self.world_effects.library());
    }

    /// The zone stage: the character held in its pose at one of a zone's spawners, under the zone's day and
    /// light rigs, its probe grid on `renderer`. No code names a zone: it's found by its stem, and all this
    /// reads of it is its document's.
    pub fn stand_in_zone(
        &mut self,
        show: ZoneShow<'_>,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let standing = self.begin_stand_in_zone(show, content)?;
        let standing = self.light_zone(standing, content, renderer, gpu)?;
        self.finish_stand_in_zone(standing, content, renderer, gpu)
    }

    /// [`Self::stand_in_zone`]'s first part, which a boot stands on a frame of its own (M4 H4): the character and
    /// the camera placed, the zone's day and light rigs read, and its probe grid, sky and reflections asked for
    /// ([`Content::ask_for_zone_look`], M5 X3). [`Self::light_zone`] is the next, on a frame of its own since M4
    /// H8: together they held a boot's frame 22 ms on an M5.
    pub fn begin_stand_in_zone(
        &mut self,
        show: ZoneShow<'_>,
        content: &mut Content,
    ) -> Result<ZoneStanding, AppInitError> {
        let ZoneShow { stem, at, walk, settings, pose, figure } = show;
        let handle = content.find_zone(stem)?;
        // Its grid, sky and reflections load while a boot screen draws, so lighting it waits for none (M5 X3).
        content.ask_for_zone_look(&handle)?;
        let zone = content.read(&handle).expect("a zone just loaded");
        let (position, yaw) = match zone.simulation.spawner(Name::new(at)) {
            Some(spawner) => (Vec3::from(spawner.position()), spawner.yaw()),
            None => standing_place(at)
                .ok_or_else(|| AppInitError::msg(format!("zone {stem} has no spawner {at:?}")))?,
        };
        let look = ZoneLook::read(&zone.presentation)
            .map_err(|error| AppInitError::msg(format!("zone {stem}'s look: {error}")))?
            .keeping_fog_volumes(content.draws_fog_volumes());
        // Its steps' prints come once its terrain's tiles are in ([`Self::light_zone`]).
        let walk = walk
            .map(|(name, metres_per_second)| {
                ZoneWalk::of(&zone.presentation, name, metres_per_second)
                    .map_err(|why| AppInitError::msg(format!("zone {stem}: {why}")))
            })
            .transpose()?;
        self.figure = figure;
        self.extract_poses();
        // The zone stage's own breeze, for a zone that names no wind.
        self.wind = lookdev::WIND;
        self.take_zone_look(look).map_err(AppInitError::msg)?;
        let world = self.ecs.world_mut();
        let place = Mat4::from_translation(position) * Mat4::from_rotation_y(yaw);
        let mut character = world.entity_mut(self.character);
        character.remove::<Turntable>();
        character.insert((pose, RenderTransform(place)));
        if let Some(mut rig) = character.get_mut::<CharacterLightRig>() {
            rig.head = figure.head;
        }
        // Behind it and a little over it, as a game's camera holds it.
        let target = position + Vec3::new(0.0, ZONE_CAMERA_HEIGHT, 0.0);
        world.insert_resource(OrbitCamera::shot(
            target,
            yaw + PI,
            ZONE_CAMERA_PITCH.to_radians(),
            ZONE_CAMERA_DISTANCE,
            ZONE_CAMERA_FOV.to_radians(),
        ));
        Ok(ZoneStanding { zone: handle, stem: stem.to_owned(), position, settings, walk })
    }

    /// [`Self::stand_in_zone`]'s second part, after [`Self::begin_stand_in_zone`]: what the zone's meshes draw
    /// through built, and its probe grid on `renderer` (M4 H8), from what the first part asked for: once that has
    /// come, it reads nothing on the frame's thread (M5 X3) but a zone walk's prints (M6 V7): with the footprints on,
    /// a walk on a zone whose ground takes a print reads its ground's layers here, once, on the stand's frame
    /// (none under `--footprints off`).
    pub fn light_zone(
        &mut self,
        mut standing: ZoneStanding,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<ZoneStanding, AppInitError> {
        let pack = sapphire_zone::pack_name(&standing.stem);
        let zone = content.begin_zone(standing.zone.id(), &pack, renderer, gpu)?;
        // The walk's prints (M6 V7), each on the kind of ground its layer names where the foot lands (M6 W13b), read
        // once here, where its terrain's tiles are in; with the footprints off, nothing is read.
        if self.footprints.on()
            && let Some(walk) = standing.walk.as_mut()
            && let Some(read) = content.read(&zone)
            && takes_prints(&read.presentation)
        {
            let layers = content.zone_ground_layers();
            if let Some(print_at) = terrain_prints(&read.presentation, layers.as_ref()) {
                let terrain = read.simulation.terrain.as_ref();
                let height_at = |x: f32, z: f32| terrain.and_then(|field| field.height_at(x, z));
                walk.footfalls = footprints::walk_footfalls(&walk.points, height_at, print_at);
            }
        }
        Ok(ZoneStanding { zone, ..standing })
    }

    /// [`Self::stand_in_zone`]'s last part, after [`Self::light_zone`]: the cells near where it
    /// stands, loaded and on `renderer`, and the zone on stage.
    pub fn finish_stand_in_zone(
        &mut self,
        standing: ZoneStanding,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        profiling::scope!("ZoneStage::open");
        let ZoneStanding { zone, stem, position, settings, walk } = standing;
        let streamer = content.preload_zone(zone, position.to_array(), settings, renderer, gpu);
        let pack = sapphire_zone::pack_name(&stem);
        let opened = ZoneStage { streamer, pack, stand: Vec3::ZERO, held_focus: None, streamed_focus: None };
        self.open_zone(opened, content).map_err(AppInitError::msg)?;
        self.zone_walk = walk;
        Ok(())
    }

    /// Walks the zone on stage's spline `name` at `metres_per_second` from its start (M6 W1b, the sandbox's
    /// `--trip-from`): what a zone walk does from its stand, for a zone a trip arrived in ([`Self::arrive_in_zone`]),
    /// where nothing stood. Its steps' prints (M6 V7) are read here, once, from the layers the trip built
    /// ([`Self::ground_layers`]), and the prints of what was walked before go. An error, changing nothing, with no
    /// zone on stage, no such spline in it, or a negative or nonfinite speed. Zero holds the start.
    pub fn walk_zone(&mut self, name: &str, metres_per_second: f32, content: &Content) -> Result<(), String> {
        let zone = self.zone.as_ref().ok_or("no zone is on stage")?;
        let read = content.read(zone.streamer.zone()).ok_or("the zone on stage isn't resident")?;
        let presentation = &read.presentation;
        let mut walk = ZoneWalk::of(presentation, name, metres_per_second)
            .map_err(|why| format!("the zone on stage: {why}"))?;
        if self.footprints.on() && takes_prints(presentation) {
            let built = self.ground_layers.is_none().then(|| content.zone_ground_layers()).flatten();
            let layers = self.ground_layers.as_deref().or(built.as_ref());
            if let Some(print_at) = terrain_prints(presentation, layers) {
                let terrain = read.simulation.terrain.as_ref();
                let height_at = |x: f32, z: f32| terrain.and_then(|field| field.height_at(x, z));
                walk.footfalls = footprints::walk_footfalls(&walk.points, height_at, print_at);
            }
        }
        self.footprints.clear();
        self.end_zone_walk();
        self.zone_walk = Some(walk);
        Ok(())
    }

    /// Takes the zone stage's walk a step on.
    pub(super) fn step_zone_walk(&mut self) {
        let Some(walk) = self.zone_walk.as_mut() else { return };
        let Some((place, facing)) = walk.advance() else { return };
        for &(_, footfall) in walk.footfalls_passed() {
            self.footprints.offer(footfall);
        }
        let character = self.character;
        let world = self.ecs.world_mut();
        let yaw = facing.x.atan2(facing.z);
        let transform = Mat4::from_translation(place) * Mat4::from_rotation_y(yaw);
        world.entity_mut(character).insert(RenderTransform(transform));
        let mut camera = world.resource_mut::<OrbitCamera>();
        camera.set_target(place + Vec3::new(0.0, ZONE_CAMERA_HEIGHT, 0.0));
        camera.look_from(yaw + PI, ZONE_CAMERA_PITCH.to_radians());
    }

    fn end_zone_walk(&mut self) {
        self.zone_walk = None;
        self.clear_walk_camps();
    }

    pub(super) fn clear_walk_camps(&mut self) {
        let Some(camps) = &mut self.walk_camps else { return };
        for (lamp, _, embers) in camps.embers.drain(..) {
            self.ecs.world_mut().despawn(lamp);
            if let Some(handle) = embers {
                self.world_effects.end(handle);
            }
        }
    }

    /// Keeps the walk's dev camps ([`Scene::set_walk_camps`]): lays them on the first step of a walk, burns
    /// those near the walker alone, and starts again any of theirs that ended (a tier's change ends them).
    pub(super) fn keep_walk_camps(&mut self) {
        let (Some(camps), Some(walk)) = (self.walk_camps.as_mut(), self.zone_walk.as_ref()) else { return };
        if camps.embers.is_empty() {
            let world = self.ecs.world_mut();
            for (at, (lamp, camp)) in WalkCamps::along(&walk.points).enumerate() {
                let position = lamp;
                let kind = LightKind::Spot {
                    direction: Vec3::NEG_Y,
                    inner_angle: 26.0_f32.to_radians(),
                    outer_angle: WalkCamps::OUTER_DEGREES.to_radians(),
                    shadow: false,
                };
                let color = Vec3::new(1.0, 0.72, 0.42);
                let light = LocalLight { position, color, intensity: 8.0, range: 12.0, kind };
                let entity = spawn_light(world, RenderLight(light), true, None);
                // Two of every three, as along the nature zone's own walk.
                if at % 3 != 2 {
                    world.entity_mut(entity).insert(RenderBeam {
                        direction: Vec3::NEG_Y,
                        half_angle: WalkCamps::OUTER_DEGREES.to_radians(),
                        radius: 0.15,
                        length: 4.0,
                        softness: 0.6,
                        strength: 1.0,
                    });
                }
                camps.embers.push((entity, camp, None));
            }
        }
        let effects = &mut self.world_effects;
        let Some(id) = effects.find("ember_drift") else { return };
        let walker = self.ecs.world().get::<RenderTransform>(self.character);
        let walker = walker.map_or(Vec3::ZERO, |transform| transform.0.w_axis.truncate());
        for (_, place, handle) in &mut camps.embers {
            let burning = handle.filter(|embers| effects.is_playing(*embers));
            *handle = match (place.distance(walker) <= WalkCamps::BURNS_WITHIN, burning) {
                (true, None) => effects.spawn(id, sapphire_vfx::Placement::at(*place)),
                (true, burning) => burning,
                (false, burning) => {
                    if let Some(embers) = burning {
                        effects.end(embers);
                    }
                    None
                }
            };
        }
    }

    /// Opens the look-dev town's zone around where the character stands in it: all of the town's cells
    /// on any tier, from anywhere in it, so its shots hold. Call after the look-dev stage or the arena is
    /// spawned.
    pub fn open_town_zone(
        &mut self,
        content: &mut Content,
        settings: StreamSettings,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let standing = self.begin_town_zone(content, settings, renderer, gpu)?;
        self.finish_town_zone(standing, content, renderer, gpu)
    }

    /// [`Self::open_town_zone`]'s first half, which a boot stands on a frame of its own (M4 Z3e): the town's pack
    /// mounted, what its meshes draw through built, and its zone loaded.
    pub fn begin_town_zone(
        &mut self,
        content: &mut Content,
        settings: StreamSettings,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<ZoneStanding, AppInitError> {
        let position = self.town_stand.ok_or_else(|| AppInitError::msg("the town isn't spawned"))?;
        let stem = lookdev::TOWN_STEM;
        let zone = content.begin_zone(lookdev::TOWN_ZONE, &sapphire_zone::pack_name(stem), renderer, gpu)?;
        Ok(ZoneStanding { zone, stem: stem.to_owned(), position, settings, walk: None })
    }

    /// [`Self::open_town_zone`]'s second half, after [`Self::begin_town_zone`]: its cells loaded and on
    /// `renderer`, and the zone on stage.
    pub fn finish_town_zone(
        &mut self,
        standing: ZoneStanding,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        profiling::scope!("ZoneStage::open");
        let ZoneStanding { zone, stem, position, settings, .. } = standing;
        let streamer = content.preload_zone(zone, position.to_array(), settings, renderer, gpu);
        let pack = sapphire_zone::pack_name(&stem);
        let opened = ZoneStage { streamer, pack, stand: position, held_focus: None, streamed_focus: None };
        self.open_zone(opened, content).map_err(AppInitError::msg)
    }

    /// Brings zone `target` in over frames, while what's on stage stays: see the [module docs](self). Asking
    /// for another gate of the same zone, or changing tiers, starts its near cells afresh. Asking for one that
    /// failed tries it again. A trip selects the destination with [`Self::select_zone`].
    pub fn prefetch_zone(&mut self, target: ZoneTarget, settings: StreamSettings) {
        let same = self.next_zones.iter().position(|next| next.target.zone == target.zone);
        if let Some(at) = same {
            if !matches!(self.next_zones[at].coming, Coming::Failed(_)) {
                if !self.next_zones[at].hurried {
                    self.next_zones[at].restream(target.arrive, settings);
                }
                return;
            }
            self.next_zones.remove(at);
        }
        self.next_zones.push(NextZone {
            target,
            settings,
            coming: Coming::Mounting { asked: false },
            version: 0,
            hurried: false,
            focus: None,
            look: ComingLook::default(),
            strikes: false,
        });
    }

    /// Whether the weather's thunder may be heard soon (M6 W8b, Z3): lightning may strike here
    /// ([`WeatherSystem::may_strike`]), or in a zone coming next whose weather, with what a trip keeps beside it, may
    /// strike ([`WeatherReach::strikes`], from the frame it's read, until it fails). What an app's audio loads the
    /// thunder by, so a trip into a storm has it decoded before its first strike, where it was asked for on the
    /// arrival's frame and the first thunders within the decode's time of it went unheard.
    #[must_use]
    pub fn may_thunder(&self) -> bool {
        let coming = |next: &NextZone| next.strikes && !matches!(next.coming, Coming::Failed(_));
        self.weather_system.may_strike()
            || self.lightning.needs_thunder()
            || self.next_zones.iter().any(coming)
    }

    /// The ambience of each zone coming next whose look is read and makes a sound (M6 U7, line 51), until it fails or
    /// arrives, when it's the stage's own ([`Self::sound`]): what an app's audio loads the cues of while they come
    /// ([`Self::ambience_cues`], `DeviceAudio::follow_zone`), as it does the thunder ([`Self::may_thunder`]), so a trip
    /// hears its zone's beds, emitters and scatterers from the arrival, where they were read on the arrival's frame and
    /// went unheard until they'd decoded.
    pub fn coming_sounds(&self) -> impl Iterator<Item = &Arc<CookedZoneSounds>> + Clone {
        self.next_zones
            .iter()
            .filter(|next| !matches!(next.coming, Coming::Failed(_)))
            .filter_map(|next| next.look.read.as_ref().map(|read| &read.sounds))
            .filter(|sounds| !sounds.is_empty())
    }

    /// Selects a trip's pack and entrance before the first readiness check. A different pack cannot reuse
    /// the pending mount, even if both supply the same zone.
    pub fn select_zone(&mut self, target: ZoneTarget, settings: StreamSettings, content: &mut Content) {
        if let Some(at) = self.next_zones.iter().position(|next| next.target.zone == target.zone) {
            if self.next_zones[at].target.pack != target.pack {
                self.next_zones.remove(at).drop_with_pack(content);
            } else {
                self.next_zones[at].hurried = false;
            }
        }
        let zone = target.zone;
        self.prefetch_zone(target, settings);
        self.hurry_zone(zone);
    }

    /// Someone's waiting for zone `zone`, under a wipe: from now on it goes as fast as it can.
    pub fn hurry_zone(&mut self, zone: AssetId) {
        if let Some(next) = self.next_zones.iter_mut().find(|next| next.target.zone == zone) {
            next.hurried = true;
        }
    }

    /// How far a zone asked for has got.
    #[must_use]
    pub fn zone_load(&self, zone: AssetId) -> ZoneLoad {
        let Some(next) = self.next_zones.iter().find(|next| next.target.zone == zone) else {
            return ZoneLoad::Waiting;
        };
        match &next.coming {
            _ if next.is_ready() => ZoneLoad::Ready,
            Coming::Failed(error) => ZoneLoad::Failed(error.clone()),
            _ => ZoneLoad::Waiting,
        }
    }

    /// The layers the zone on stage's terrain paints, as its footsteps read them (M6 W13c, the
    /// [`terrain`](crate::terrain#the-grounds-layers-off-the-frame-m6-w13c) module): those a trip's zone built on a
    /// job before it was ready to arrive in, which [`Self::arrive_in_zone`] takes, or those a fight's load gave
    /// ([`Self::hold_ground_layers`]). `None` for a zone naming no layer's kind, and once the zone closes.
    #[must_use]
    pub fn ground_layers(&self) -> Option<Arc<sapphire_zone::GroundLayers>> {
        self.ground_layers.clone()
    }

    /// Holds `layers` as the zone on stage's ([`Self::ground_layers`]): what a fight's load built as it loaded.
    pub fn hold_ground_layers(&mut self, layers: Option<Arc<sapphire_zone::GroundLayers>>) {
        self.ground_layers = layers;
    }

    /// Takes the layers footsteps read ([`Self::ground_layers`]) as the zone on stage's recooked terrain has them, once
    /// they're built again, brushes' live pushes laid over them, and reads a zone walk's prints still to come again.
    /// Whether it took any.
    pub(super) fn follow_ground(&mut self, content: &mut Content) -> bool {
        let Some(layers) = content.take_ground_again() else { return false };
        self.ground_layers = layers;
        #[cfg(feature = "dev")]
        {
            let none = crate::terrain::PushedGround::default();
            let pushed = content.pushed_ground().unwrap_or(&none);
            if let Some(layers) = self.ground_layers.as_mut().filter(|_| !pushed.is_empty()) {
                let layers = Arc::make_mut(layers);
                for (cell, control) in pushed.controls() {
                    layers.lay_cell(cell, control);
                }
            }
            self.reprint_walk(content, pushed);
        }
        true
    }

    /// After a live terrain push landed on `content` (M6 W14c, [`Content::edit_terrain`]): the layers footsteps read
    /// ([`Self::ground_layers`]) take every pushed cell's control map, and a zone walk standing on ground that takes
    /// prints reads its steps still to come again, on the pushed cells' heights and layers. Returns the layers, for
    /// a fight's arena to take (its footsteps read its own copy). Copies the layers whole while another holder shares
    /// them: a fight's arena gives its copy back first (`take_ground_layers(None)`), so they're laid in place.
    #[cfg(feature = "dev")]
    pub fn follow_terrain_push(&mut self, content: &Content) -> Option<Arc<sapphire_zone::GroundLayers>> {
        let pushed = content.pushed_ground().filter(|pushed| !pushed.is_empty())?;
        if let Some(layers) = &mut self.ground_layers {
            let layers = Arc::make_mut(layers);
            for (cell, control) in pushed.controls() {
                layers.lay_cell(cell, control);
            }
        }
        self.reprint_walk(content, pushed);
        self.ground_layers.clone()
    }

    /// The zone walk's steps still to come read again on `pushed` (M6 W14c), as [`Self::light_zone`] read them.
    #[cfg(feature = "dev")]
    fn reprint_walk(&mut self, content: &Content, pushed: &crate::terrain::PushedGround) {
        if !self.footprints.on() {
            return;
        }
        let (Some(walk), Some(zone)) = (self.zone_walk.as_mut(), self.zone.as_ref()) else { return };
        let Some(read) = content.read(zone.streamer.zone()) else { return };
        if !takes_prints(&read.presentation) {
            return;
        }
        // The layers held, which the push laid already; else the cook's, laid here.
        let built =
            self.ground_layers.is_none().then(|| content.zone_ground_layers()).flatten().map(|mut layers| {
                for (cell, control) in pushed.controls() {
                    layers.lay_cell(cell, control);
                }
                layers
            });
        let layers = self.ground_layers.as_deref().or(built.as_ref());
        let Some(print_at) = terrain_prints(&read.presentation, layers) else { return };
        let field = read.simulation.terrain.as_ref();
        let height_at = |x: f32, z: f32| {
            pushed.height_at(x, z).unwrap_or_else(|| field.and_then(|field| field.height_at(x, z)))
        };
        let fresh = footprints::walk_footfalls(&walk.points, height_at, print_at);
        walk.take_footfalls_to_come(fresh);
    }

    /// The bytes of every ground's layers the stage holds (M6 W13c): the zone on stage's, and those zones coming
    /// next built, which the memory ledger counts within the terrain's CPU row.
    #[must_use]
    pub fn ground_layer_bytes(&self) -> u64 {
        let coming = self.next_zones.iter().filter_map(|next| next.look.ground.layers());
        self.ground_layers.iter().chain(coming).map(|layers| layers.bytes()).sum()
    }

    /// The layers zone `zone`, coming next, built for its footsteps (M6 W13c): `None` until they're built, and for
    /// a zone naming no layer's kind or nobody asked for. What a trip's tests read.
    #[cfg(all(test, feature = "dev"))]
    #[must_use]
    pub(crate) fn zone_built_ground(&self, zone: AssetId) -> Option<Arc<sapphire_zone::GroundLayers>> {
        let next = self.next_zones.iter().find(|next| next.target.zone == zone)?;
        next.look.ground.layers().cloned()
    }

    /// Makes a zone that's [`ZoneLoad::Ready`] the one on stage, where it lies, with the focus at where it's
    /// arrived at, and its look the stage's ([`ZoneLook`]; its grid goes on the renderer with the next content
    /// update): the town's dressing goes, the last zone goes, entities and handles, and its pack unmounts, and
    /// any other zone that was coming goes the same way, since from here what's next is the new zone's to say
    /// ([`Self::prefetch_exits`]). What the new zone prefetches stays mounted, and coming if it was: a hub's
    /// next zone, the one just left among them, isn't mounted again on every visit (M5 M6). Under a wipe,
    /// because everything moves at once. The new zone's cells come from the next frame on, within its budget,
    /// until [`Self::zone_settled`], and the mesh pool gives back the last zone's room meanwhile: the wipe holds
    /// until [`Self::zone_arrived`], and [`Self::end_arrival`] lets it go. `None` for a zone that isn't ready.
    pub fn arrive_in_zone(&mut self, zone: AssetId, content: &mut Content) -> Option<ArrivedZone> {
        let at = self.next_zones.iter().position(|next| next.target.zone == zone)?;
        self.next_zones[at].follow_revision(content);
        if !self.next_zones[at].is_ready() {
            return None;
        }
        // The stage takes the look first, read and checked as the zone came: should it not take, nothing
        // switches, the content's look included, and the zone can't come (Z3 review F4).
        let read = self.next_zones[at].look.read.take().expect("a ready zone's look was read");
        if let Err(error) = self.take_zone_look(read) {
            tracing::error!(target: LOG_TARGET, %zone, error, "a zone's look didn't take");
            self.next_zones[at].fail_look(format!("its look: {error}"), content);
            return None;
        }
        #[cfg(feature = "dev")]
        {
            self.zone_air.look_version = Some((zone, self.next_zones[at].version));
        }
        let NextZone { target, coming, focus, mut look, .. } = self.next_zones.remove(at);
        let focus = focus.expect("a ready zone prefetched the cells near its arrival");
        // The layers its footsteps read, built as it came (M6 W13c): the swap only takes them.
        self.ground_layers = look.ground.take();
        let Coming::Near(streamer) = coming else { unreachable!("it was just looked at") };
        let (server, _) = content.streaming_parts();
        let arrived = server.get(streamer.zone()).expect("a zone ready to arrive in is resident");
        let ahead: Vec<String> = arrived
            .simulation
            .exits
            .iter()
            .filter(|exit| exit.prefetch)
            .map(|exit| exit.pack.as_str().to_owned())
            .collect();
        let foliage = (look.foliage, look.foliage_meshes, look.foliage_atlases, look.far_trees);
        content.watch_zone(streamer.zone(), &target.pack);
        content.arrive_zone_draws(look.draws);
        content.arrive_in_zone(look.grid, look.sky, look.reflections, look.water, look.terrain, foliage);
        // The arrived zone's water (M6 W5), as `open_zone` takes it: its splashes declared while it holds water it
        // draws.
        self.wakes.water_drawn = content.draws_water();
        // Who was followed where means nothing in another zone (M6 H6b): each starts afresh.
        self.wakes.forget();
        self.wakes.zone_water = self.wakes.water_drawn && content.holds_zone_water();
        self.take_zone_sheds(content);
        // The arriving zone's plan is the stage's now: whether it may lay a cover, for the press (M6 V8a).
        content.set_zone_covers(self.may_cover());
        let left = self.close_zone_keeping(content, &ahead);
        self.leave_town();
        for mut next in std::mem::take(&mut self.next_zones) {
            if ahead.contains(&next.target.pack) {
                next.hurried = false;
                self.next_zones.push(next);
            } else {
                next.drop_with_pack(content);
            }
        }
        self.zone = Some(ZoneStage {
            streamer: *streamer,
            pack: target.pack,
            stand: Vec3::ZERO,
            held_focus: Some(focus),
            streamed_focus: None,
        });
        Some(ArrivedZone { focus: Vec3::from(focus), left })
    }

    /// Takes `look` in place of what the stage has (M5 M6): its day, light rigs and wind, or the stage's own again
    /// for what it names none of; its weather, dry with none; its fog over the day's, its height base in the
    /// zone's space; its rooms (M6 U5); its weather plan, arriving in the plan's state, or the stage's own
    /// states and plan again with none (M6 W8a); and its atmosphere volumes in place of the last zone's, in the
    /// zone's space, which is the world's for a zone whose look the stage takes, since a stand and an arrival
    /// lie where the zone's document says (M6 V1); and its wind volumes as the wind field's candidates in place of
    /// the last zone's, in the same space, beside the app's (M6 Y1b); and its fog volumes, in the same space (M6 V2).
    /// Volumes the stage placed itself stay.
    /// Its probe grid and sky are the content's.
    pub fn take_zone_look(&mut self, look: ZoneLook) -> Result<(), String> {
        let ZoneLook {
            day,
            rigs,
            wind,
            weather,
            fog,
            froxels,
            rooms,
            weather_plan,
            volumes,
            wind_volumes,
            fog_volumes,
            sounds,
            effects,
            ambience,
            prints,
        } = look;
        self.zone_air.prints = prints;
        // The last zone's prints lie on its ground, not this one's (M6 V7): a trip, an arrival or a stand clears them.
        self.footprints.clear();
        self.zone_air.effects =
            EffectPipelines::of(effects.iter().map(String::as_str), self.world_effects.library());
        self.zone_air.plan_given_back = weather_plan.is_none();
        let (zone_day, zone_rigs) = (day.is_some(), rigs.is_some());
        let world = self.ecs.world();
        // The stage's own weather is what lies beneath the tool's plan, if one is laid (M6 Y9).
        let (system, tool_plan) = (&self.weather_system, &self.zone_air.tool_plan);
        let own = self.zone_air.own.get_or_insert_with(|| {
            Box::new(StageLook {
                day: world.resource::<TimeOfDay>().timeline().clone(),
                rigs: world.resource::<LightRigs>().0.clone(),
                wind: self.wind,
                weather: match tool_plan.as_deref() {
                    Some((_, beneath)) => beneath.clone(),
                    None => (Arc::clone(system.document()), system.plan().cloned()),
                },
            })
        });
        let (day, rigs, wind) = (
            day.unwrap_or_else(|| own.day.clone()),
            rigs.unwrap_or_else(|| own.rigs.clone()),
            wind.unwrap_or(own.wind),
        );
        let (document, plan) = match weather_plan {
            Some(WeatherSetup { document, plan }) => (document, Some(plan)),
            None => (Arc::clone(&own.weather.0), own.weather.1.clone()),
        };
        self.time_of_day_mut().set_timeline(day).map_err(|error| error.to_string())?;
        self.ecs.world_mut().insert_resource(LightRigs(rigs));
        (self.zone_air.zone_day, self.zone_air.zone_rigs) = (zone_day, zone_rigs);
        self.wind = wind;
        self.zone_air.weather = weather;
        self.zone_air.fog = fog;
        self.zone_air.froxels = froxels;
        self.zone_air.rooms = rooms;
        self.zone_air.sounds = sounds;
        self.ambient_life.set_zone(ambience);
        self.lay_weather_plan(document, plan);
        self.wind_volumes.set_zone(&wind_volumes);
        self.zone_air.fog_volumes = fog_volumes;
        let mut time_of_day = self.ecs.world_mut().resource_mut::<TimeOfDay>();
        for id in self.zone_air.volumes.drain(..) {
            time_of_day.remove_volume(id);
        }
        self.zone_air.volumes = volumes.into_iter().map(|volume| time_of_day.add_volume(volume)).collect();
        Ok(())
    }

    /// Takes a save of the stage's own day (Z3 review F5): live at once, unless a zone's own day is, when it waits
    /// in [`ZoneAir::own`] for a zone that names none. Either way a zone naming none gets it from then on, not the
    /// day the stage had before a zone's first replaced it. A day that isn't complete is refused either way.
    pub(super) fn take_stage_day(&mut self, timeline: TodTimeline) -> Result<(), String> {
        if self.zone_air.zone_day {
            if let Some(group) = TodGroups::REQUIRED.first_missing_from(timeline.groups()) {
                return Err(TodError::Incomplete(group).to_string());
            }
        } else {
            self.time_of_day_mut().set_timeline(timeline.clone()).map_err(|error| error.to_string())?;
        }
        if let Some(own) = &mut self.zone_air.own {
            own.day = timeline;
        }
        Ok(())
    }

    /// Takes the look of the zone on stage again as it recooks (hot reload, Z3 review F5): a save of the day or rigs
    /// file a zone names recooks its `.szone` (the cook's key holds those files' bytes), whose new version this
    /// reads, as an arrival would. One that doesn't read leaves the look live as it is, logged. Only for a zone whose
    /// look the stage took, on a stand or an arrival; allocates nothing while nothing changed.
    #[cfg(feature = "dev")]
    pub(super) fn follow_zone_look(&mut self, content: &Content) {
        let Some(zone) = self.zone.as_ref().filter(|_| self.zone_air.own.is_some()) else {
            self.zone_air.look_version = None;
            return;
        };
        let handle = zone.streamer.zone();
        let now = (handle.id(), content.version_of(handle));
        match self.zone_air.look_version {
            Some(was) if was == now => return,
            Some(was) if was.0 == now.0 => {}
            // A zone new on stage: its arrival or stand took the look.
            _ => {
                self.zone_air.look_version = Some(now);
                return;
            }
        }
        let keep_fog = content.draws_fog_volumes();
        let read = content.read(handle).map(|zone| ZoneLook::read(&zone.presentation));
        let Some(read) = read.map(|read| read.map(|look| look.keeping_fog_volumes(keep_fog))) else { return };
        self.zone_air.look_version = Some(now);
        let zone = now.0;
        match read.and_then(|look| self.take_zone_look(look)) {
            Ok(()) => tracing::info!(target: LOG_TARGET, %zone, "a recooked zone's look is on"),
            Err(error) => {
                tracing::error!(target: LOG_TARGET, %zone, error, "a recooked zone's look didn't take")
            }
        }
    }

    /// Takes a save of the stage's own light rigs, as [`Self::take_stage_day`] takes its day.
    pub(super) fn take_stage_light_rigs(&mut self, rigs: LightRigLibrary) {
        if !self.zone_air.zone_rigs {
            self.ecs.world_mut().insert_resource(LightRigs(rigs.clone()));
        }
        if let Some(own) = &mut self.zone_air.own {
            own.rigs = rigs;
        }
    }

    /// The zone on stage, if there's one.
    #[must_use]
    pub fn zone_on_stage(&self) -> Option<AssetId> {
        self.zone.as_ref().map(|zone| zone.streamer.zone().id())
    }

    /// Whether the zone's first cells are in, by the focus [`Self::arrive_in_zone`] gave it.
    #[must_use]
    pub fn zone_settled(&self) -> bool {
        self.zone.as_ref().is_some_and(|zone| zone.streamer.first_cells_in())
    }

    /// Whether a trip's arrival can end, its wipe let go: the zone's first cells are in, the renderer's mesh
    /// pool has given back what the zone left held, down to its floor (M5 D9,
    /// [`Content::meshes_given_back`]), the first view's streamed textures are at their plan (M5 Z2,
    /// [`Content::textures_at_plan`]), its reflection probes are whole (M6 E4, [`Content::reflections_whole`]), and
    /// its foliage's kinds are in the foliage field (M6 G2b, [`Content::zone_field_kinds_in`]).
    #[must_use]
    pub fn zone_arrived(&self, content: &Content) -> bool {
        self.zone_settled()
            && content.meshes_given_back()
            && content.textures_at_plan()
            && content.reflections_whole()
            && content.zone_field_kinds_in()
    }

    /// Whether the zone on stage, if there is one, has nothing left to stream at its focus that a frame draws: its
    /// last streaming pass scanned the zone and streamed from where the camera is now, and left no place in reach
    /// with entities to come ([`StreamStats::unready`], which a streamer counts only in an update once its zone is
    /// ready: a preload or a prefetch scans without counting it, so a pass from the focus is asked for too; the
    /// ring loaded ahead of the focus draws nothing, so it isn't waited for), or its streaming is held (a held
    /// streamer does nothing and its counts stand still), and every cell's plants are in the foliage field, its
    /// grass whole (M6 G2b, [`Content::zone_field_settled`]). What a capture waits for, since loads finish on the
    /// asset server's threads and the streamer's budget is wall-clock time. An encounter holds the streaming from a
    /// frame's `follow_content`, which a capture's steps and its settle don't run, so the hold this sees is only
    /// one a trip's lost frames set: mid-encounter, a capture streams the camera's focus as if nothing held it.
    #[must_use]
    pub fn zone_streaming_settled(&self, content: &Content) -> bool {
        self.zone_streaming_unsettled(content).is_none()
    }

    /// Why the zone on stage's streaming hasn't settled ([`Self::zone_streaming_settled`]), the first reason
    /// found, with its streamer's counts; `None` once it has, or with no zone.
    #[must_use]
    pub fn zone_streaming_unsettled(&self, content: &Content) -> Option<(&'static str, StreamStats)> {
        let zone = self.zone.as_ref()?;
        let stats = zone.streamer.stats();
        if !stats.held {
            let eye = self.ecs.world().resource::<OrbitCamera>().eye();
            let focus = zone.held_focus.unwrap_or((eye + zone.stand).to_array());
            if !zone.streamer.scanned() {
                return Some(("its streamer hasn't scanned the zone", stats));
            }
            if zone.streamed_focus != Some(focus) {
                return Some(("no pass has streamed from the camera's focus", stats));
            }
            if stats.unready > 0 {
                return Some(("places in reach have entities to come", stats));
            }
        }
        if content.zone_field_settled() {
            None
        } else if !content.zone_field_kinds_in() {
            Some(("the foliage field's kinds aren't in", stats))
        } else {
            Some(("cells wait to go into the foliage field", stats))
        }
    }

    /// The arrival's over: streaming goes by the camera's eye from here on, and the mesh pool grows as the
    /// zone needs, no longer asked to compact.
    pub fn end_arrival(&mut self, content: &mut Content) {
        if let Some(zone) = &mut self.zone {
            zone.held_focus = None;
        }
        content.end_giving_back();
    }

    /// The zone on stage's exit called `name`, the hash of it, if there's a zone on stage with that exit.
    #[must_use]
    pub fn zone_exit(&self, name: u64, content: &mut Content) -> Option<ZoneTarget> {
        let zone = self.zone.as_ref()?;
        let (server, _) = content.streaming_parts();
        let zone = server.get(zone.streamer.zone())?;
        let exit = zone.simulation.exits.iter().find(|exit| exit.id.to_native() == name)?;
        Some(ZoneTarget {
            zone: exit.to,
            pack: exit.pack.as_str().to_owned(),
            arrive: exit.arrive.to_native(),
        })
    }

    /// Brings in what the zone on stage says is likely next: its exits with `prefetch`, which is what makes it
    /// a hub. Costs what those are worth for as long as it's there, and [`Self::arrive_in_zone`] gives it back.
    pub fn prefetch_exits(&mut self, content: &mut Content, settings: StreamSettings) {
        let Some(zone) = &self.zone else { return };
        let (server, _) = content.streaming_parts();
        let Some(zone) = server.get(zone.streamer.zone()) else { return };
        let targets: Vec<ZoneTarget> = zone
            .simulation
            .exits
            .iter()
            .filter(|exit| exit.prefetch)
            .map(|exit| ZoneTarget {
                zone: exit.to,
                pack: exit.pack.as_str().to_owned(),
                arrive: exit.arrive.to_native(),
            })
            .collect();
        for target in targets {
            // A hub can have several exits to one zone. Keep the first guess and never redirect a trip.
            if let Some(next) = self.next_zones.iter_mut().find(|next| next.target.zone == target.zone)
                && !matches!(next.coming, Coming::Failed(_))
            {
                if !next.hurried {
                    next.restream(next.target.arrive, settings);
                }
                continue;
            }
            self.prefetch_zone(target, settings);
        }
    }

    /// Takes the zone down, entities and handles at once, and unmounts its pack: a zone change, under a
    /// wipe (M3 W4). What's unused of its assets goes with the call, and what the app holds unloads as
    /// it lets go.
    pub fn close_zone(&mut self, content: &mut Content) -> Option<Result<UnmountReport, MountError>> {
        // An empty look restores the stage's own day, rigs, wind and plan, including any edits
        // made while the zone was open. An arrival has already installed its replacement instead.
        if self.zone_air.own.is_some() {
            self.take_zone_look(ZoneLook::default()).expect("the stage's own day was already complete");
            self.zone_air.own = None;
            self.zone_air.plan_given_back = false;
        }
        self.zone_air.sky = None;
        self.zone_air.sheds = EffectPipelines::default();
        #[cfg(feature = "dev")]
        {
            self.zone_air.look_version = None;
        }
        content.leave_zone();
        content.set_zone_covers(self.may_cover());
        self.ground_layers = None;
        // A partially opened zone can have prints even without a look.
        self.footprints.clear();
        self.zone_air.prints = false;
        // And its water's splashes (M6 W5): a stage left with no zone declares none.
        self.wakes.zone_water = false;
        self.wakes.forget();
        self.close_zone_keeping(content, &[])
    }

    /// [`Self::close_zone`], its pack left mounted if `kept` names it: then `None`, as nothing was given back.
    fn close_zone_keeping(
        &mut self,
        content: &mut Content,
        kept: &[String],
    ) -> Option<Result<UnmountReport, MountError>> {
        self.end_groups();
        self.end_zone_walk();
        let ZoneStage { streamer, pack, .. } = self.zone.take()?;
        self.leave_ambient();
        let (server, _, _, field) = content.zone_streaming_parts();
        let effects = &mut self.world_effects;
        let world = self.ecs.world_mut();
        let mut host = Host {
            zone: streamer.zone().id(),
            world,
            effects,
            field,
            find: &|_| None,
            to_world: Mat4::IDENTITY,
            undrawn: &[],
        };
        streamer.close(&mut host);
        server.update();
        (!kept.contains(&pack)).then(|| server.unmount(&pack))
    }

    /// What this frame's zones on their way took on the CPU, mounting, loading and streaming around where
    /// they're arrived at, beside `Content::zone_prewarm_time`: a bench's prefetch cost (M3 Z1).
    pub fn prefetch_time(&self) -> std::time::Duration {
        self.prefetch_time
    }

    /// How far the zone stage's walk has gone along its rail, in metres: where a bench's frame was on its
    /// tour (M5 B4). `None` without a walk.
    pub fn zone_walked(&self) -> Option<f32> {
        self.zone_walk.as_ref().map(ZoneWalk::walked)
    }

    /// Puts the zone stage's walk back at its rail's start, for a bench to walk the same tour again; the next
    /// step moves the character and the camera there, and the crowd forgets the cell it held, so the walk
    /// stands whom it stood the first time (M6 X4), and the last walk's footprints go (M6 V7). Nothing without a
    /// walk.
    pub fn restart_zone_walk(&mut self) {
        if let Some(walk) = &mut self.zone_walk {
            (walk.leg, walk.along, walk.next_footfall) = (0, 0.0, 0);
            self.ambient.forget_own_cell();
            // Each walk prints its own trail (M6 V7).
            self.footprints.clear();
        }
    }

    /// What the zone's streaming did this frame and where it stands, with a zone open.
    pub fn stream_stats(&self) -> Option<StreamStats> {
        self.zone.as_ref().map(|zone| zone.streamer.stats())
    }

    /// Asks the zone to stream for these points, in the world, beside the view's eye, from the next frame on
    /// and until asked again: where a timeline's camera is about to cut, so that the cut lands on cells
    /// already placed (M3 Q3). Past [`AHEAD`](sapphire_world::streaming::AHEAD) of them, the rest are left out.
    pub fn stream_ahead(&mut self, points: impl IntoIterator<Item = Vec3>) {
        let (slots, count) = &mut self.stream_ahead;
        *count = 0;
        for (slot, point) in slots.iter_mut().zip(points) {
            *slot = point;
            *count += 1;
        }
    }

    /// What the zone streams by, with a zone open: its radii and the budget a frame's work shares.
    pub fn stream_settings(&self) -> Option<StreamSettings> {
        self.zone.as_ref().map(|zone| zone.streamer.settings())
    }

    /// Holds the zone's streaming where it is, or lets it go: a fight holds it while an encounter runs
    /// (M3 W5), so its frames neither ask for nor place a cell. Nothing without a zone open.
    pub fn hold_zone_streaming(&mut self, held: bool) {
        if let Some(zone) = &mut self.zone {
            zone.streamer.hold(held);
        }
    }

    /// Places what the zone's load screen brought in ([`Self::finish_stand_in_zone`], [`Self::finish_town_zone`]):
    /// the first streaming update after a preload places every cell it loaded, at once. A boot does it on a frame
    /// of its own under the boot screen, where it was the title's first frame (M4 H8); otherwise the next frame's
    /// [`Self::follow_content`] does. Nothing without a zone open.
    pub fn place_zone(&mut self, content: &mut Content) {
        self.refresh_destinations(content);
        self.stream_zone(content);
    }

    pub(super) fn refresh_destinations(&mut self, content: &mut Content) {
        for next in &mut self.next_zones {
            next.follow_revision(content);
        }
    }

    /// Runs this frame's streaming, after the content's update. Allocates nothing while nothing changes.
    pub(super) fn stream_zone(&mut self, content: &mut Content) {
        if let Some(zone) = &mut self.zone {
            let eye = self.ecs.world().resource::<OrbitCamera>().eye();
            let focus = zone.held_focus.unwrap_or((eye + zone.stand).to_array());
            zone.streamed_focus = Some(focus);
            let (points, count) = &self.stream_ahead;
            let mut ahead = [[0.0; 3]; sapphire_world::streaming::AHEAD];
            for (slot, point) in ahead.iter_mut().zip(&points[..*count]) {
                *slot = (*point + zone.stand).to_array();
            }
            let to_world = Mat4::from_translation(-zone.stand);
            let restand = content.take_zone_stand_ins_moved();
            let (server, meshes, undrawn, field) = content.zone_streaming_parts();
            field.grass_chunks = zone.streamer.settings().budget.grass_chunks;
            let effects = &mut self.world_effects;
            let world = self.ecs.world_mut();
            let mut host = Host {
                zone: zone.streamer.zone().id(),
                world,
                effects,
                field,
                find: &meshes,
                to_world,
                undrawn,
            };
            if restand {
                // Its terrain was refused, or taken again after: every cell is placed again, its stand-ins drawn
                // or not as they now are (M6 W13a).
                zone.streamer.clear(&mut host);
            }
            zone.streamer.update_ahead(focus, &ahead[..*count], server, &mut host);
            // The shelter about the eye, from the tiles in (M6 W6), whatever falls: the wet surfaces, the cover and the
            // characters' weather read it too.
            let presentation = server.get(zone.streamer.zone()).map(|zone| &zone.presentation);
            match presentation {
                Some(presentation) => {
                    let id = zone.streamer.zone().id();
                    self.shelter.follow(
                        (id, presentation),
                        &zone.streamer,
                        server,
                        eye + zone.stand,
                        zone.stand,
                    );
                }
                None => self.shelter.clear(),
            }
            // The grass about the camera's own eye, not a held focus (M6 W15a), once the streaming's parts are done.
            drop(meshes);
            let at = eye + zone.stand;
            content.follow_zone_grass(zone.streamer.zone(), [at.x, at.z], (-zone.stand).to_array());
        } else {
            self.shelter.clear();
            // A whole layout's grass about the camera's eye (M6 W14c), its zone lying at the world's origin.
            if let Some(zone) = self.layout_zone() {
                let eye = self.ecs.world().resource::<OrbitCamera>().eye();
                content.follow_zone_grass(zone, [eye.x, eye.z], [0.0; 3]);
            }
        }
        self.follow_ambient(content);
        let stopwatch = sapphire_time::Stopwatch::start();
        // A tool's weather is the frame's whatever a zone says (M5 L4), declared with the scene's if wet.
        let tool_weather = self.weather.is_some();
        // What a trip keeps of the weather (M6 Y2): an override, the stage's own plan for a zone naming none, and the
        // tool's plan over any zone's (M6 Y9).
        let (own, system) = (&self.zone_air.own, &self.weather_system);
        let tool_plan = self.zone_air.tool_plan.as_deref().map(|(tool, _)| tool);
        // The tool's moon (`--moon-phase`, M6 V11) whatever the zone's day keys, as `may_show_optics` counts it.
        let tool_moon = self.moon_phase.is_some_and(|phase| !phase.is_full());
        let carried = |names_a_plan: bool| {
            let own_plan = |read: Air| {
                let reads = |plan: &WeatherPlan, document: &WeatherDocument| match read {
                    Air::Wet => plan.may_be_wet(document),
                    Air::Falls => plan.may_precipitate(document),
                    Air::Storms => plan.may_storm(document),
                    Air::Optics => plan.may_show_halo_or_aurora(document),
                    Air::Covers => plan.may_cover(document),
                    Air::Strikes => plan.may_strike(document),
                    Air::Chills => plan.may_chill(document),
                };
                let stage_plan = !names_a_plan
                    && match own {
                        Some(own) => own.weather.1.as_ref().is_some_and(|plan| reads(plan, &own.weather.0)),
                        None => system.plan().is_some_and(|plan| reads(plan, system.document())),
                    };
                stage_plan || tool_plan.is_some_and(|tool| reads(&tool.plan, &tool.document))
            };
            Carried {
                wet: system.override_wets() || own_plan(Air::Wet),
                falls: system.override_falls() || system.tool_falls() || own_plan(Air::Falls),
                storms: system.override_storms() || system.tool_storms() || own_plan(Air::Storms),
                optics: tool_moon
                    || system.override_halo_or_aurora()
                    || system.tool_halo_or_aurora()
                    || own_plan(Air::Optics),
                covers: system.override_covers() || system.tool_covers() || own_plan(Air::Covers),
                strikes: system.override_strikes() || system.tool_strikes() || own_plan(Air::Strikes),
                chills: system.override_chills() || system.tool_chills() || own_plan(Air::Chills),
            }
        };
        let (library, on) = (self.world_effects.library(), self.effects_on());
        for next in &mut self.next_zones {
            next.advance(content, tool_weather, &carried, (library, on));
        }
        self.prefetch_time = stopwatch.elapsed();
    }

    /// Draws what the zone has placed with its meshes on a new `renderer`: after device loss or for a new
    /// quality tier.
    pub fn set_zone_meshes(&mut self, content: &mut Content, renderer: &mut Renderer, gpu: &GpuContext) {
        for next in &mut self.next_zones {
            // Its sky, water and plants are on their way there again: it waits for them as it did the first time.
            next.look.ready = false;
            if let Coming::Near(streamer) = &mut next.coming {
                content.finish_zone_meshes(streamer.as_mut(), renderer, gpu);
            }
        }
        content.finish_zone_field(renderer, gpu);
        if let Some(zone) = &mut self.zone {
            content.finish_zone_meshes(&mut zone.streamer, renderer, gpu);
        }
        self.set_ambient_meshes(content, renderer, gpu);
        let Some(zone) = &mut self.zone else { return };
        let (_, meshes) = content.streaming_parts();
        let world = self.ecs.world_mut();
        for placed in zone.streamer.placed_mut() {
            if let Some((entity, handle)) =
                placed.drawn().and_then(|(entity, mesh)| Some((entity, meshes(mesh)?)))
            {
                let mut entity = world.entity_mut(entity);
                if let Some(mut prop) = entity.get_mut::<PropMesh>() {
                    prop.mesh = Some(handle);
                    // One that has gone stays gone.
                    if !entity.contains::<RenderMesh>() {
                        continue;
                    }
                }
                entity.insert(RenderMesh(handle));
            }
        }
    }
}

/// What [`Scene::arrive_in_zone`] did.
#[derive(Debug)]
pub struct ArrivedZone {
    /// Where it's arrived at, in the world.
    pub focus: Vec3,
    /// What closing the last zone came to, if there was one.
    pub left: Option<Result<UnmountReport, MountError>>,
}

/// A zone light as the scene's entity: a lamp follows the night, and a flickering light flickers (M6 V3). Each kind
/// is spawned whole, so a light with neither makes the archetypes, and the order extraction writes them in, it made
/// before.
pub(super) fn spawn_light(
    world: &mut World,
    render: RenderLight,
    at_night: bool,
    flicker: Option<CookedFlicker>,
) -> Entity {
    let intensity = render.0.intensity;
    match (at_night, flicker) {
        (false, None) => world.spawn(render).id(),
        (true, None) => world.spawn((Lamp { intensity }, render)).id(),
        (false, Some(flicker)) => world.spawn((render, Flickering::new(intensity, flicker))).id(),
        (true, Some(flicker)) => {
            world.spawn((Lamp { intensity }, render, Flickering::new(intensity, flicker))).id()
        }
    }
}

/// Places what the streamer says in the scene's world, its effects in the world's effects, and its cells' plants
/// on their way to the foliage field.
struct Host<'a, F> {
    zone: AssetId,
    world: &'a mut World,
    effects: &'a mut WorldEffects,
    field: &'a mut crate::zone_field::ZoneField,
    /// A mesh's handle on the renderer. A mesh the server calls ready has one.
    find: &'a F,
    to_world: Mat4,
    /// Meshes it places undrawn, sorted: the stand-ins for a terrain the renderer draws (M6 W13a,
    /// [`Content::zone_streaming_parts`]).
    undrawn: &'a [AssetId],
}

impl<F: Fn(AssetId) -> Option<MeshHandle>> Host<'_, F> {
    /// Places `mesh` as an entity that draws it, a part of `cell` if it's in one.
    fn place(&mut self, mesh: AssetId, transform: Mat4, cell: Option<InCell>) -> ZoneEntity {
        if self.undrawn.binary_search(&mesh).is_ok() {
            return ZoneEntity(Placed::Suppressed);
        }
        let mut entity = self.world.spawn(RenderTransform(self.to_world * transform));
        if let Some(cell) = cell {
            entity.insert(RenderCell(CellPart { cell: cell.index, proxy: cell.proxy }));
        }
        match (self.find)(mesh) {
            Some(handle) => {
                entity.insert(RenderMesh(handle));
            }
            None => tracing::warn!(target: LOG_TARGET, %mesh, "a zone's mesh isn't on the renderer"),
        }
        ZoneEntity(Placed::Entity { entity: entity.id(), mesh: Some(mesh) })
    }
}

impl<F: Fn(AssetId) -> Option<MeshHandle>> CellHost for Host<'_, F> {
    type Placed = ZoneEntity;

    /// What's in no cell is the zone's backdrop, which never fades near the eye.
    fn place_mesh(&mut self, mesh: AssetId, transform: Mat4, cell: Option<InCell>) -> ZoneEntity {
        let placed = self.place(mesh, transform, cell);
        if let (ZoneEntity(Placed::Entity { entity, .. }), None) = (&placed, cell) {
            self.world.resource_mut::<RenderExtract>().never_fades(*entity);
        }
        placed
    }

    /// A floater (M6 H5) is its mesh with a [`Floater`] at its rest in the world, which the scene's floaters pose.
    fn place_floating(
        &mut self,
        mesh: AssetId,
        transform: Mat4,
        cell: Option<InCell>,
        floats: Floats,
    ) -> ZoneEntity {
        let placed = self.place_mesh(mesh, transform, cell);
        if let ZoneEntity(Placed::Entity { entity, mesh: Some(_) }) = placed {
            let floater = Floater::in_zone(transform, floats, self.to_world.w_axis.truncate());
            self.world.entity_mut(entity).insert(floater);
        }
        placed
    }

    fn place_prop(&mut self, prop: &ArchivedCookedProp, look: &ArchivedCookedPropLook) -> ZoneEntity {
        use sapphire_ground::{GroundProp, Pose, PropNumber, Shape, Weight};
        let (position, rotation) = (Vec3::from(prop.position()), Quat::from_array(prop.rotation()));
        // In no cell, and no backdrop either: it fades near the eye as a cell's things do.
        let placed = self.place(look.mesh, Mat4::from_rotation_translation(rotation, position), None);
        if let ZoneEntity(Placed::Entity { entity, .. }) = placed {
            let id = prop.id.to_native();
            let lies = GroundProp {
                number: PropNumber(id),
                named: Some(id),
                shape: match prop.shape() {
                    PropShape::Box { half_extents } => Shape::Box { half_extents: Vec3::from(half_extents) },
                    PropShape::Sphere { radius } => Shape::Sphere { radius },
                    PropShape::Capsule { half_height, radius } => Shape::Capsule { half_height, radius },
                },
                pose: Pose::new(self.to_world.transform_point3(position), rotation),
                velocity: Vec3::ZERO,
                spin: Vec3::ZERO,
                weight: if prop.light { Weight::Light } else { Weight::Heavy },
            };
            let mesh = (self.find)(look.mesh);
            self.world.entity_mut(entity).insert(PropMesh { mesh, lies, drawn: lies.number });
        }
        placed
    }

    fn place_light(&mut self, light: &ArchivedCookedLight, beam: Option<&ArchivedCookedBeam>) -> ZoneEntity {
        let intensity = light.intensity.to_native();
        let render = RenderLight(LocalLight {
            position: self.to_world.transform_point3(Vec3::from(light.position())),
            color: Vec3::from(light.color()),
            intensity,
            range: light.range.to_native(),
            kind: match light.shape() {
                CookedLightShape::Point => LightKind::Point,
                CookedLightShape::Spot { direction, inner_angle, outer_angle, shadow } => {
                    LightKind::Spot { direction: Vec3::from(direction), inner_angle, outer_angle, shadow }
                }
            },
        });
        let entity = spawn_light(self.world, render, light.at_night, light.flicker());
        // Its beam (M6 V10): down its spot, or straight down from a point light, lit as the light is each frame.
        if let Some(beam) = beam {
            let direction = match light.shape() {
                CookedLightShape::Spot { direction, .. } => Vec3::from(direction),
                CookedLightShape::Point => Vec3::NEG_Y,
            };
            self.world.entity_mut(entity).insert(RenderBeam {
                direction,
                half_angle: light.beam_degrees().to_radians(),
                radius: beam.radius.to_native(),
                length: beam.length.to_native(),
                softness: beam.softness.to_native(),
                strength: beam.strength.to_native(),
            });
        }
        ZoneEntity(Placed::Entity { entity, mesh: None })
    }

    fn place_effect(&mut self, effect: &ArchivedCookedEffect) -> ZoneEntity {
        ZoneEntity(Placed::Effect(self.effects.place_in_zone(effect, self.to_world, Some(self.zone))))
    }

    fn place_scatter(&mut self, coord: [i32; 2], set: &ArchivedScatterSet) -> ZoneEntity {
        // A zone's space moves into the world's by its stand alone.
        self.field.cells.place(coord, set, self.to_world.w_axis.truncate().to_array());
        ZoneEntity(Placed::Scatter(coord))
    }

    fn replace_scatter(&mut self, _old: ZoneEntity, coord: [i32; 2], set: &ArchivedScatterSet) -> ZoneEntity {
        self.field.scatter_reloaded(coord);
        self.place_scatter(coord, set)
    }

    fn remove(&mut self, placed: ZoneEntity) {
        match placed.0 {
            Placed::Suppressed => {}
            Placed::Entity { entity, .. } => {
                self.world.despawn(entity);
            }
            Placed::Effect(effect) => self.effects.release(effect),
            Placed::Scatter(coord) => self.field.cells.remove(coord),
        }
    }
}

#[cfg(test)]
mod day;

#[cfg(test)]
mod tests {
    use super::*;

    /// A zone placing an effect in banded light declares the sprites' banded variant (M6 N5), so its first puff
    /// builds nothing on its frame, and one placing a banded strip the variant's ribbon path alone (M6 N6b); the
    /// shipped effects, none banded, declare neither.
    #[test]
    fn placed_banded_effects_declare_the_banded_variant() {
        let declared = |library: &sapphire_vfx::EffectLibrary, effect: &str| {
            let mut inventory = PipelineInventory::default();
            EffectPipelines::of([effect], library).declare(&mut inventory);
            (inventory.effects, inventory.effect_bands, inventory.effect_strip_bands)
        };
        let shipped = sapphire_vfx::EffectLibrary::default_effects();
        let mut banded = shipped.clone();
        assert!(crate::vfx::lay_banded_dust(&mut banded));
        assert!(crate::vfx::lay_banded_strips(&mut banded) > 0);
        assert_eq!(declared(&banded, "dust_puff"), (true, true, false));
        assert_eq!(declared(&banded, "arc_beam"), (true, false, true));
        assert_eq!(declared(&shipped, "dust_puff"), (true, false, false));
        assert_eq!(declared(&shipped, "arc_beam"), (true, false, false));
    }

    #[test]
    fn a_walk_retires_its_route_lamps_and_beams() {
        let mut scene = Scene::new([[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
        let counts = |scene: &mut Scene| {
            let world = scene.world_mut();
            let lamps = world.query::<&RenderLight>().iter(world).count();
            let beams = world.query::<&RenderBeam>().iter(world).count();
            (lamps, beams)
        };
        let initial = counts(&mut scene);
        scene.zone_walk = Some(ZoneWalk::new(vec![Vec3::ZERO, Vec3::NEG_Z * 80.0], 0.1, vec![]));
        scene.step_zone_walk();
        for _ in 0..2 {
            scene.set_walk_camps(true);
            scene.keep_walk_camps();
            assert_eq!(counts(&mut scene), (initial.0 + 4, initial.1 + 3));
            scene.set_walk_camps(false);
            assert_eq!(counts(&mut scene), initial);
        }
        scene.set_walk_camps(true);
        scene.keep_walk_camps();
        scene.end_zone_walk();
        scene.step_zone_walk();
        assert_eq!(scene.zone_walked(), None);
        assert_eq!(counts(&mut scene), initial);
    }

    /// The dev camps stand every spacing along a rail, round its corner, each lamp over its left and each camp on its
    /// right (M6 V17).
    #[test]
    fn the_walk_camps_stand_along_the_rail_round_its_corners() {
        let rail = [Vec3::ZERO, Vec3::new(0.0, 0.0, -50.0), Vec3::new(30.0, 0.0, -50.0)];
        let camps: Vec<(Vec3, Vec3)> = WalkCamps::along(&rail).collect();
        assert_eq!(camps.len(), 4, "at 0, 20, 40 and 60 of 80 metres: {camps:?}");
        let (lamp, camp) = camps[1];
        assert!(lamp.abs_diff_eq(Vec3::new(-2.0, 4.5, -20.0), 1e-4), "left of the first leg: {lamp}");
        assert!(camp.abs_diff_eq(Vec3::new(2.5, 0.0, -20.0), 1e-4), "right of it: {camp}");
        let (lamp, camp) = camps[3];
        assert!(lamp.abs_diff_eq(Vec3::new(10.0, 4.5, -52.0), 1e-4), "left of the second: {lamp}");
        assert!(camp.abs_diff_eq(Vec3::new(10.0, 0.0, -47.5), 1e-4), "right of it: {camp}");
    }

    /// The zone stage's walk goes the rail's length at its speed, faces along each leg, carries over a corner
    /// what it had left of a step, and ends at the rail's end; and offers each of its prints once it's passed it
    /// (M6 V7).
    #[test]
    fn a_zone_walk_goes_round_its_corners_and_stops_at_the_end() {
        let points = vec![Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 1.0)];
        let print = Print { shape: 0, shade: [0.5; 3], lifetime: 60.0, refill: sapphire_zone::Refill::Snow };
        let footfalls = footprints::walk_footfalls(&points, |_, _| None, |_| Some(print));
        assert_eq!(footfalls.len(), 3, "at 0, 1 and 2 m");
        let mut walk = ZoneWalk::new(points, 0.75, footfalls);
        assert_eq!(walk.walked(), 0.0);
        assert_eq!(walk.footfalls_passed().len(), 1, "the first step, where it stands");
        let (place, facing) = walk.advance().expect("under way");
        assert!(walk.footfalls_passed().is_empty());
        assert!(place.distance(Vec3::new(0.0, 0.0, 0.75)) < 1e-5, "{place}");
        assert!(facing.distance(Vec3::Z) < 1e-5);
        let (place, facing) = walk.advance().expect("past the corner");
        assert!(place.distance(Vec3::new(0.5, 0.0, 1.0)) < 1e-5, "{place}");
        assert!(facing.distance(Vec3::X) < 1e-5);
        assert!((walk.walked() - 1.5).abs() < 1e-5, "{}", walk.walked());
        let passed: Vec<f32> = walk.footfalls_passed().iter().map(|(along, _)| *along).collect();
        assert_eq!(passed, [1.0], "the corner's");
        assert_eq!(walk.advance(), Some((Vec3::new(1.0, 0.0, 1.0), Vec3::X)));
        assert_eq!(walk.walked(), 2.0);
        assert_eq!(walk.footfalls_passed().len(), 1, "the final print");
        assert!(walk.advance().is_none());
        assert!(walk.footfalls_passed().is_empty());
    }

    #[test]
    fn a_walk_holds_its_last_position_and_aim_even_in_one_step() {
        let end = Vec3::new(1.0, 0.0, 1.0);
        let points = vec![Vec3::ZERO, Vec3::Z, end, end];
        let mut still = ZoneWalk::new(points.clone(), 0.0, Vec::new());
        for _ in 0..2 {
            assert_eq!(still.advance(), Some((Vec3::ZERO, Vec3::Z)));
        }
        for step in [2.0, 4.0] {
            let mut scene = Scene::new([[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
            scene.zone_walk = Some(ZoneWalk::new(points.clone(), step, Vec::new()));
            for _ in 0..2 {
                assert_eq!(scene.zone_walked(), Some(0.0));
                for _ in 0..2 {
                    scene.step_zone_walk();
                    assert_eq!(scene.zone_walked(), Some(2.0));
                    let transform = scene.world().get::<RenderTransform>(scene.character()).unwrap().0;
                    assert_eq!(transform.w_axis.truncate(), end);
                    assert!(transform.z_axis.truncate().abs_diff_eq(Vec3::X, 1e-5));
                    let view = scene.camera().listener();
                    assert!(
                        (view.position + view.forward).abs_diff_eq(end + Vec3::Y * ZONE_CAMERA_HEIGHT, 1e-5)
                    );
                }
                scene.restart_zone_walk();
            }
        }
    }

    /// M6 W14c (line 42's review): a live push under a zone walk's rail moves the prints still to come onto the
    /// pushed heights and kinds, and leaves those already offered as they were.
    #[cfg(feature = "dev")]
    #[test]
    fn a_push_moves_the_walks_prints_still_to_come() {
        let points = vec![Vec3::ZERO, Vec3::new(0.0, 0.0, 4.0)];
        let snow = Print { shape: 0, shade: [0.5; 3], lifetime: 60.0, refill: sapphire_zone::Refill::Snow };
        let flat = footprints::walk_footfalls(&points, |_, _| Some(0.0), |_| Some(snow));
        assert_eq!(flat.len(), 5, "at 0 to 4 m");
        let mut walk = ZoneWalk::new(points.clone(), 1.0, flat);
        walk.advance();
        assert_eq!(walk.footfalls_passed().len(), 2, "at 0 and 1 m");
        // The push raises the ground 2 m past 2.5 m along, where its prints fill with sand.
        let sand = Print { refill: sapphire_zone::Refill::Sand, ..snow };
        let raised = |_: f32, z: f32| Some(if z > 2.5 { 2.0 } else { 0.0 });
        let fresh =
            footprints::walk_footfalls(&points, raised, |at| Some(if at.z > 2.5 { sand } else { snow }));
        walk.take_footfalls_to_come(fresh);
        let heights: Vec<f32> = walk.footfalls.iter().map(|(_, footfall)| footfall.at.y).collect();
        assert_eq!(heights, [0.0, 0.0, 0.0, 2.0, 2.0], "the steps at 3 and 4 m on the pushed ground");
        assert_eq!(walk.footfalls[4].1.print.refill, sapphire_zone::Refill::Sand);
        walk.advance();
        walk.advance();
        let passed: Vec<f32> = walk.footfalls_passed().iter().map(|(along, _)| *along).collect();
        assert_eq!(passed, [2.0, 3.0], "each offered once");
    }

    /// A walk over a bridge lays no print on the ground under it; where its line runs a little over the ground, or under
    /// it, its steps are still the ground's.
    #[test]
    fn a_walk_over_a_bridge_prints_nothing_under_it() {
        let points = vec![Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.5, 6.0)];
        let snow = Print { shape: 0, shade: [0.5; 3], lifetime: 60.0, refill: sapphire_zone::Refill::Snow };
        let ground = |_: f32, z: f32| match z {
            1.5..3.5 => Some(-4.0),
            4.5.. => Some(1.0),
            _ => Some(0.0),
        };
        let footfalls = footprints::walk_footfalls(&points, ground, |_| Some(snow));
        let laid: Vec<(f32, f32)> = footfalls.iter().map(|(along, step)| (*along, step.at.y)).collect();
        assert_eq!(laid, [(0.0, 0.0), (1.0, 0.0), (4.0, 0.0), (5.0, 1.0), (6.0, 1.0)]);
    }

    #[test]
    fn a_place_to_stand_is_four_numbers() {
        let (place, yaw) = standing_place("-24, 0, 30.5,90").expect("a place");
        assert_eq!(place, Vec3::new(-24.0, 0.0, 30.5));
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        for not in ["player_start", "1,2,3", "1,2,3,4,5", "1,2,x,4", "1,2,inf,4", ""] {
            assert!(standing_place(not).is_none(), "{not:?}");
        }
    }
}
