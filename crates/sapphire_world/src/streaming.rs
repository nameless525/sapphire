//! Activating a zone's cells by distance, within a budget (spec §5.21, M3 W2).
//!
//! A [`Streamer`] holds a zone and a focus, the point presentation looks from. Each frame it asks for the
//! meshes of the cells near the focus, turns the ones that have landed into entities of whatever hosts it
//! ([`CellHost`]), and takes apart what the focus has left, within [`StreamBudget`]'s N entities or M µs.
//! The [backdrop](sapphire_zone::Place::Backdrop) stays for as long as the zone does. A place's placed effects (M6
//! N9) come and go with its meshes and lights, each one of the budget's entities. A cell's shelter tile (M6 W6) is
//! asked for with its meshes and let go of with them, and never holds a place back: [`Streamer::shelter_tile`]. A cell
//! that holds nothing has a tile too where a roof of the next one reaches it: that tile is a place of its own, its
//! cell's square for its bounds, and places nothing.
//!
//! # Three radii
//!
//! By a place's bounds' distance from the focus in XZ: within [`StreamSettings::activate`] its entities
//! exist; within [`StreamSettings::load`] its meshes are on their way, so walking up to it finds them
//! ready; past [`StreamSettings::release`] its entities go and its handles with them. Between them a
//! place stays as it is, which is what stops a walk along a radius flapping.
//!
//! # Asked ahead
//!
//! A camera cut jumps the focus, maybe hundreds of metres, in one frame, and walking up to a place is what
//! the load radius hides. So presentation that knows where a cut will land says so ahead of it
//! ([`Streamer::update_ahead`], M3 Q3): each point it names streams as the focus does, nearest of them all
//! first, and the cut finds its cells placed. [`StreamStats::unready`] says when a frame's focus stood within
//! the activation radius of a place with entities still to come, which a cut asked ahead never shows.
//!
//! # Far cells' proxies (M6 J7b)
//!
//! A zone that cooks proxies has one coarse mesh a cell standing in for the rest of it
//! ([`ZonePresentation::proxies`](sapphire_zone::ZonePresentation::proxies)), which a renderer draws in the
//! cell's place past its far line. With [`StreamSettings::proxies`] on, a cell loads its proxy with its
//! other meshes and places it last, as part of the cell ([`InCell::proxy`]); off, it never asks for it, so
//! what streams is what it was before proxies were.
//!
//! # Far dressing (M6 W22b)
//!
//! A zone's far rocks and landmarks are flagged in its presentation
//! ([`ZonePresentation::far`](sapphire_zone::ZonePresentation::far)), each the backdrop's. With
//! [`StreamSettings::far`] off (Mobile-Low's tier) a place never asks for or places them, so one cook serves a
//! tier that draws them and one that doesn't; on, every instance is placed.
//!
//! # Foliage's scatter (M6 G2b)
//!
//! A zone with foliage has a scatter set a cell its layers reach
//! ([`ZonePresentation::foliage`](sapphire_zone::ZonePresentation::foliage)), which streams as a place of its own,
//! its cell's square for its bounds: within the activation radius its `.sscatter` is loaded and handed to the host
//! read in place ([`CellHost::place_scatter`]), which puts its plants in the renderer's foliage field; past the
//! release radius it's taken out as anything placed is. A set is one of the budget's entities, whatever it holds:
//! what the field does with its chunks a frame is the host's to budget. Past the activation radius no plant is
//! placed: the far layer is a zone's impostors (W16), not its sets. A set's place counts as any place does in
//! [`StreamStats`] (`places`, `active`, `loading`, `loaded`, `pending`, `unready`), so a zone with foliage reads
//! more of them than it has cells, and a set in range holds back readiness as a cell does
//! ([`Streamer::first_cells_in`], a hold): a zone's plants are in when its first cells are.
//!
//! # A zone's props (M7 D3b)
//!
//! Its crates and barrels ([`ZonePresentation::props`](sapphire_zone::ZonePresentation::props)) are in no cell, since a
//! prop doesn't stay in the one it began in. They're a place of their own, there for as long as the zone is, as the
//! backdrop: each is handed to the host once its mesh is in ([`CellHost::place_prop`]), which moves it from then on. A zone
//! without any has no such place, and streams as it did before there were props.
//!
//! # Presentation only
//!
//! **The simulation streams nothing** (m3-plan §3). Nothing here runs in a fixed step, and no simulation
//! crate can link this one (`[simulation]` in `xtask/layers.toml`). A cell's entities draw and that's
//! all: the sandbox's `replays` test runs a fight with streaming off, on, and on another budget, and the
//! checksums hold.
//!
//! # Paced by steps (M6 fix)
//!
//! A frame's work stops at whichever of [`StreamBudget`]'s limits runs out first, and its time is the wall
//! clock's: on a slow machine a frame can stop early and a cell land a frame later. A game, a bench and a timed
//! run want that. A counting walk, whose rows CI holds exactly on every machine, wants what a frame does to follow
//! from its fixed steps alone: [`StreamPace::Steps`] stops only at the entities, and a frame that went over the
//! time still counts in [`StreamStats::over_budget_frames`], reported and not acted on. The stage sets it for a
//! counting walk, and for a capture's sequence (M6 W25), whose every run is owed the same pictures, and lands what
//! a frame asked for by the next while it fits the tier's upload budget a frame (`sapphire_stage`'s
//! `Content::set_stream_pace`); this module reads no clock but the [`Stopwatch`] it always had.
//!
//! # Held
//!
//! A fight holds its zone's streaming while an encounter runs ([`Streamer::hold`], M3 W5): no place is
//! asked for, placed or taken down, whatever the focus does, so a fight's frames carry none of it. Let go,
//! the next update looks again from where the focus is then and catches up within the budget. A hold takes
//! hold only once an update has streamed and found nothing near the focus unready: a fight that starts while
//! its zone is still coming in, as one loaded or captured at its start does, gets its ground first.
//!
//! # What going inactive gives back
//!
//! The streamer's handles, which is all it holds. A released mesh stays cached in the server until a
//! budget needs the room or its pack is unmounted, as anything unused does. What the renderer holds for
//! it goes when the server unloads it, which the app sees to (`GpuAssets`, M3 W3).

use std::collections::BTreeSet;
use std::time::Duration;

use sapphire_assets::mesh::Mesh;
use sapphire_assets::{
    AssetId, AssetKind, AssetServer, Handle, LoadError, LoadPriority, LoadState, Upload, UploadError,
};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_time::Stopwatch;
use sapphire_zone::{
    ArchivedCookedBeam, ArchivedCookedEffect, ArchivedCookedLight, ArchivedCookedProp,
    ArchivedCookedPropLook, ArchivedPlaceContents, ArchivedScatterSet, ArchivedShelterTile,
    ArchivedZonePresentation, Bounds, Floats, ScatterSet, ShelterTile, Zone,
};

const LOG_TARGET: &str = "sapphire_world::streaming";

/// How much activation may do in a frame: whichever runs out first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamBudget {
    /// Entities placed or removed.
    pub entities: u32,
    /// Time in [`Streamer::update`], in microseconds. This is also what [`StreamStats`] is read against:
    /// m3-plan §3.2's row for streaming activation.
    pub micros: u32,
    /// Grass chunks a host puts in the foliage field a frame, over every cell (M6 G2b,
    /// [`FieldCells`](crate::field::FieldCells)): a cell's trees and cover go at once.
    pub grass_chunks: u32,
    /// Whether [`Self::micros`] stops a frame's work, or only [`Self::entities`] does (the
    /// [module docs](self#paced-by-steps-m6-fix)).
    pub pace: StreamPace,
}

impl StreamBudget {
    /// §3.2's row on Desktop-Low.
    pub const DESKTOP: Self = Self { entities: 64, micros: 500, grass_chunks: 8, pace: StreamPace::Clock };
    /// §3.2's row on Mobile-Low.
    pub const MOBILE: Self = Self { entities: 32, micros: 1_000, grass_chunks: 4, pace: StreamPace::Clock };

    /// Whether a frame's work that has taken `elapsed` has spent the budget's time: never at
    /// [`StreamPace::Steps`].
    #[must_use]
    pub fn time_spent(&self, elapsed: Duration) -> bool {
        self.pace == StreamPace::Clock && elapsed >= Duration::from_micros(u64::from(self.micros))
    }
}

/// What stops a frame's streaming besides its entities (the [module docs](self#paced-by-steps-m6-fix)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StreamPace {
    /// The wall clock too, at [`StreamBudget::micros`]: a game, a bench and a timed run.
    #[default]
    Clock,
    /// Nothing else: a counting walk or a capture's sequence, whose every frame does what its fixed steps ask,
    /// however long it takes.
    /// [`StreamStats::over_budget_frames`] still counts the frames that took longer than the time.
    Steps,
}

/// How a zone streams: three radii in metres, in rising order (see the [module docs](self)), a budget, and
/// whether cells place their proxies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamSettings {
    pub activate: f32,
    pub load: f32,
    pub release: f32,
    pub budget: StreamBudget,
    /// Each cell loads and places its proxy too, where its zone cooked one (M6 J7b, the
    /// [module docs](self#far-cells-proxies-m6-j7b)): on where the renderer draws far cells as their proxies.
    pub proxies: bool,
    /// The zone's [backdrop](sapphire_zone::Place::Backdrop) is placed: on unless a measure leaves it out (M6 W22's
    /// `--far-land off`, the far ring's and the outcrops' arm).
    pub backdrop: bool,
    /// The zone's far dressing is placed (M6 W22b, [the module docs](self#far-dressing-m6-w22b)): on but where a
    /// tier leaves it out.
    pub far: bool,
}

impl StreamSettings {
    /// Desktop's: past the fog's first distance at a street's scale, and about a hundred 64 m cells.
    pub const DESKTOP: Self = Self {
        activate: 256.0,
        load: 320.0,
        release: 384.0,
        budget: StreamBudget::DESKTOP,
        proxies: false,
        backdrop: true,
        far: true,
    };
    /// A phone's: a quarter of the cells, for a quarter of §3.4's draws.
    pub const MOBILE: Self = Self {
        activate: 128.0,
        load: 176.0,
        release: 224.0,
        budget: StreamBudget::MOBILE,
        proxies: false,
        backdrop: true,
        far: true,
    };
}

/// What hosts a zone's entities: the streamer says what should exist, in the zone's space, and this makes
/// it so (the stage does, with `RenderMesh` and `RenderLight`).
pub trait CellHost {
    /// One thing placed, to be given back to [`Self::remove`].
    type Placed;

    /// Places `mesh`, which is ready in the asset server, at `transform`, as part of a zone's cell, or of the
    /// backdrop for `None`: what the renderer's far line takes as one (M6 J7b).
    fn place_mesh(&mut self, mesh: AssetId, transform: Mat4, cell: Option<InCell>) -> Self::Placed;

    /// Places `mesh` as [`Self::place_mesh`] does, an instance that rides the water as `floats` says (M6 H5,
    /// `sapphire_zone::floaters`): what draws it moves it each frame from `transform`, its rest. A host that moves
    /// nothing places it at rest.
    fn place_floating(
        &mut self,
        mesh: AssetId,
        transform: Mat4,
        cell: Option<InCell>,
        floats: Floats,
    ) -> Self::Placed {
        let _ = floats;
        self.place_mesh(mesh, transform, cell)
    }

    /// Places one of the zone's props (M7 D3b), as `look` draws it, where its document stands it. What draws it moves it
    /// from there, by the prop's ID. A host that moves nothing leaves it there.
    fn place_prop(&mut self, prop: &ArchivedCookedProp, look: &ArchivedCookedPropLook) -> Self::Placed {
        let turned = Quat::from_array(prop.rotation());
        self.place_mesh(look.mesh, Mat4::from_rotation_translation(turned, Vec3::from(prop.position())), None)
    }

    /// Places `light`, with its `beam` if it has one (M6 V10).
    fn place_light(&mut self, light: &ArchivedCookedLight, beam: Option<&ArchivedCookedBeam>)
    -> Self::Placed;

    /// Places `effect`, one of the zone's placed effects (M6 N9): the world's effects play it while it's placed
    /// ([`WorldEffects::place`](crate::effects::WorldEffects::place)).
    fn place_effect(&mut self, effect: &ArchivedCookedEffect) -> Self::Placed;

    /// Places the cell `coord`'s scatter set (M6 G2b, the [module docs](self#foliages-scatter-m6-g2b)), read in
    /// place: its plants by kind and chunk, the kinds being its zone's foliage's.
    fn place_scatter(&mut self, coord: [i32; 2], set: &ArchivedScatterSet) -> Self::Placed;

    /// Replaces one resident set in the same update. A field can overwrite the cell directly.
    fn replace_scatter(
        &mut self,
        old: Self::Placed,
        coord: [i32; 2],
        set: &ArchivedScatterSet,
    ) -> Self::Placed {
        self.remove(old);
        self.place_scatter(coord, set)
    }

    /// Removes what [`Self::place_mesh`], [`Self::place_prop`], [`Self::place_light`], [`Self::place_effect`] or
    /// [`Self::place_scatter`] gave.
    fn remove(&mut self, placed: Self::Placed);
}

/// What a mesh [`CellHost::place_mesh`] places is of its cell (M6 J7b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InCell {
    /// The cell's index in the zone's cells.
    pub index: u32,
    /// It is the cell's proxy ([the module docs](self#far-cells-proxies-m6-j7b)).
    pub proxy: bool,
}

/// What the streamer did and where it stands (R9), read against [`StreamBudget`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    /// Cells, the backdrop if there is one, each scatter set's own place (M6 G2b), and each shelter tile's whose cell
    /// holds nothing else: the counts of places below, and [`Self::unready`], count sets' places beside cells'. A
    /// tile's is active once the tile is asked for, and never unready.
    pub places: u32,
    /// Places with all their entities.
    pub active: u32,
    /// Places whose meshes are on their way.
    pub loading: u32,
    /// Places with their meshes held and not all their entities.
    pub loaded: u32,
    /// Places that couldn't load, which try again once the focus has left and come back.
    pub failed: u32,
    /// Places with work still to do.
    pub pending: u32,
    /// Entities that exist.
    pub entities: u32,
    /// This frame's work.
    pub placed: u32,
    pub removed: u32,
    pub time: Duration,
    /// The slowest frame so far, with frames that placed nothing counted.
    pub peak_time: Duration,
    /// Frames so far that took longer than [`StreamBudget::micros`].
    pub over_budget_frames: u64,
    /// Entities placed and removed since the streamer started.
    pub total_placed: u64,
    pub total_removed: u64,
    /// Places within the activation radius of this frame's focus, not the points asked ahead, with entities
    /// still to come and meshes that haven't failed: what the view may be missing.
    pub unready: u32,
    /// Frames so far that ended with any such place.
    pub unready_frames: u64,
    /// Places whose meshes were asked for this frame, and since the streamer started: what streaming
    /// asked of the asset server.
    pub asked: u32,
    pub total_asked: u64,
    /// Whether it's held ([`Streamer::hold`]), and the frames it's spent held.
    pub held: bool,
    pub held_frames: u64,
    /// Scatter sets placed and taken out this frame, and placed now (M6 G2b): of the entities above.
    pub scatter_placed: u32,
    pub scatter_removed: u32,
    pub scatter_sets: u32,
}

/// How many points [`Streamer::update_ahead`] streams for beside the focus: a timeline's next cuts.
pub const AHEAD: usize = 4;

/// How far a place's meshes, and its scatter set, have got.
enum Meshes {
    /// Not asked for, or let go of.
    None,
    /// A background frame spent its allowance partway through this place's mesh IDs.
    Asking(Vec<Handle<Mesh>>),
    Loading(Loads),
    Loaded(Loads),
    /// Stays so, and takes no time, until the focus has been past [`StreamSettings::release`] or a pack changes.
    Failed,
}

/// What a place asked the server for: its meshes, or a scatter place's set.
struct Loads {
    meshes: Vec<Handle<Mesh>>,
    scatter: Option<Handle<ScatterSet>>,
}

/// What a place's distance from the focus asks of it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Want {
    /// Nothing: past the release radius.
    Nothing,
    /// Nothing changed: between the radii.
    Keep,
    /// Its meshes on their way.
    Loaded,
    /// All its entities.
    Active,
}

/// A cell, the backdrop, or the zone's props.
struct StreamPlace<P> {
    /// The contents' index: a cell's, or [`BACKDROP`]; the props' is [`PROPS`], who have none; a scatter place's is its
    /// set's among the zone's foliage cells, which a cell's can equal, so its warnings name `scatter` too, and a
    /// shelter place's its tile's among the zone's.
    index: u32,
    /// Its bounds' least and greatest corners, in XZ.
    least: [f32; 2],
    most: [f32; 2],
    /// What it needs loaded before anything of it is placed. Its whole mesh, then each instance's, then its
    /// proxy's.
    mesh_ids: Box<[AssetId]>,
    /// What it places: its whole mesh, its instances, its lights, its effects, then its proxy.
    items: u32,
    /// Its range in the zone's placed effects (M6 N9), which the contents don't hold.
    effects: std::ops::Range<usize>,
    /// Its proxy, if the settings place proxies and its zone cooked it one (M6 J7b).
    proxy: Option<AssetId>,
    /// The zone's indices of the instances it places, where the settings leave some of its out (M6 W22b's far
    /// dressing); `None` where it places every one of its contents'.
    kept: Option<Box<[u32]>>,
    /// Its cell's shelter tile (M6 W6), if the zone has one for it.
    shelter: Option<AssetId>,
    /// The tile, while its meshes are asked for or held.
    shelter_handle: Option<Handle<ShelterTile>>,
    /// A scatter place's set and its cell (M6 G2b), which is all it places: it has no contents.
    scatter: Option<(AssetId, [i32; 2])>,
    /// Generation copied to the host. None for a placed set means replacement is pending.
    scatter_version: Option<u32>,
    /// From the nearest of the focus and the points asked ahead: what streams it.
    distance: f32,
    /// From the focus alone: what the view needs now.
    shown: f32,
    want: Want,
    meshes: Meshes,
    /// What exists: its first `placed.len()` items, so taking some away and adding them again needs no
    /// other state.
    placed: Vec<P>,
}

/// Which [`StreamPlace`] is the backdrop.
const BACKDROP: u32 = u32::MAX;

/// Which one has the zone's props (M7 D3b). They're all in one, there for as long as the zone is, since a prop goes where
/// it's pushed and belongs to no cell. A zone with none has no such place.
const PROPS: u32 = u32::MAX - 1;

impl<P> StreamPlace<P> {
    fn new(
        index: u32,
        contents: &ArchivedPlaceContents,
        zone: &ArchivedZonePresentation,
        proxies: bool,
        far: bool,
    ) -> Self {
        let Bounds { min, max } = contents.bounds();
        let instances = contents.instances();
        let kept: Option<Box<[u32]>> =
            (!far && instances.clone().any(|index| zone.is_far(index))).then(|| {
                instances.clone().filter(|&index| !zone.is_far(index)).map(|index| index as u32).collect()
            });
        let placed_instances = kept.as_ref().map_or(instances.len(), |kept| kept.len());
        let whole = contents.mesh.as_ref().copied();
        let every = kept.is_none().then_some(instances).into_iter().flatten();
        let some = kept.iter().flat_map(|kept| kept.iter().map(|&index| index as usize));
        let of_instances = every.chain(some).map(|index| zone.instances[index].mesh);
        let proxy = if proxies && index != BACKDROP {
            zone.proxies.get(index as usize).and_then(|proxy| proxy.as_ref().copied())
        } else {
            None
        };
        let count = whole.is_some() as usize + placed_instances + proxy.is_some() as usize;
        // Keep first occurrence order, including which missing dependency is diagnosed first.
        let ids = whole.into_iter().chain(of_instances).chain(proxy);
        let mesh_ids = if count <= 8 {
            let mut unique = Vec::with_capacity(count);
            for id in ids {
                if !unique.contains(&id) {
                    unique.push(id);
                }
            }
            unique.into_boxed_slice()
        } else {
            let mut seen = BTreeSet::new();
            ids.filter(|id| seen.insert(*id)).collect()
        };
        let effects = zone.effects_of((index != BACKDROP).then_some(index));
        let items = whole.is_some() as usize
            + placed_instances
            + contents.lights().len()
            + effects.len()
            + proxy.is_some() as usize;
        Self {
            index,
            least: [min[0], min[2]],
            most: [max[0], max[2]],
            mesh_ids,
            items: items as u32,
            effects,
            proxy,
            kept,
            shelter: None,
            shelter_handle: None,
            scatter: None,
            scatter_version: None,
            distance: f32::INFINITY,
            shown: f32::INFINITY,
            want: Want::Nothing,
            meshes: Meshes::None,
            placed: Vec::new(),
        }
    }

    /// The place of the shelter tile `shelter` (M6 W6), number `index` of its zone's, whose cell at `coord` holds
    /// nothing else: it loads the tile as a cell does its own, and places nothing.
    fn shelter(index: u32, coord: [i32; 2], shelter: AssetId, cell_size: f32) -> Self {
        Self {
            items: 0,
            scatter: None,
            shelter: Some(shelter),
            ..Self::scatter(index, coord, shelter, cell_size)
        }
    }

    /// The place of a cell's scatter set `scatter` (M6 G2b), number `index` of its zone's, its bounds the cell's
    /// square on a grid of `cell_size`.
    fn scatter(index: u32, coord: [i32; 2], scatter: AssetId, cell_size: f32) -> Self {
        let least = coord.map(|value| value as f32 * cell_size);
        Self {
            index,
            least,
            most: least.map(|value| value + cell_size),
            mesh_ids: Box::default(),
            items: 1,
            effects: 0..0,
            proxy: None,
            kept: None,
            shelter: None,
            shelter_handle: None,
            scatter: Some((scatter, coord)),
            scatter_version: None,
            distance: f32::INFINITY,
            shown: f32::INFINITY,
            want: Want::Nothing,
            meshes: Meshes::None,
            placed: Vec::new(),
        }
    }

    /// The place of a zone's props, if it has any. All it places is their meshes, one each, in the zone's order.
    fn props(zone: &ArchivedZonePresentation) -> Option<Self> {
        let first = zone.props.first()?.mesh;
        let mut mesh_ids: Vec<AssetId> = zone.props.iter().map(|look| look.mesh).collect();
        mesh_ids.sort_unstable();
        mesh_ids.dedup();
        Some(Self {
            mesh_ids: mesh_ids.into_boxed_slice(),
            items: zone.props.len() as u32,
            scatter: None,
            ..Self::scatter(PROPS, [0; 2], first, 0.0)
        })
    }

    /// Its contents in the zone: a cell's or the backdrop's, not a scatter's, a shelter's or the props'.
    fn contents<'a>(&self, zone: &'a ArchivedZonePresentation) -> &'a ArchivedPlaceContents {
        if self.index == BACKDROP {
            zone.backdrop.as_ref().expect("a backdrop place is only made from a zone's backdrop")
        } else {
            &zone.cells[self.index as usize].contents
        }
    }

    fn replacing_scatter(&self) -> bool {
        self.scatter.is_some() && !self.placed.is_empty() && self.scatter_version.is_none()
    }

    /// Whether what the focus asks of it is done, or can't be until something changes.
    fn settled(&self) -> bool {
        if self.replacing_scatter() {
            return false;
        }
        let complete = self.placed.len() == self.items as usize;
        match (self.want, &self.meshes) {
            (Want::Nothing, Meshes::None | Meshes::Failed) => self.placed.is_empty(),
            (Want::Nothing, _) => false,
            (Want::Active, Meshes::Failed) => true,
            // Even an empty cell needs to finish its request for near_is_loaded.
            (Want::Active, Meshes::Loaded(_)) => complete,
            (Want::Active | Want::Loaded, Meshes::None | Meshes::Asking(_) | Meshes::Loading(_)) => false,
            (Want::Loaded, Meshes::Loaded(_) | Meshes::Failed) => true,
            (Want::Keep, Meshes::Loading(_)) => false,
            (Want::Keep, _) => true,
        }
    }
}

/// A zone's cells, activating and going inactive around a focus. See the [module docs](self).
pub struct Streamer<P> {
    zone: Handle<Zone>,
    settings: StreamSettings,
    /// The version of the zone `places` was made from.
    built: Option<u32>,
    /// Last publication checked for changed scatter in resident cells.
    reloads: u64,
    /// [`AssetServer::pack_changes`] as the failed places were last given another try.
    pack_changes: u64,
    places: Vec<StreamPlace<P>>,
    /// Places with work to do, nearest the focus first, as of the last rescan.
    pending: Vec<u32>,
    /// Where the focus was at the last rescan.
    scanned: Option<[f32; 2]>,
    /// Where the points asked ahead were at the last rescan.
    scanned_ahead: [Option<[f32; 2]>; AHEAD],
    /// The next update places everything it can, after a load screen ([`Self::preload`]).
    unbudgeted: bool,
    /// Does nothing until let go ([`Self::hold`]), once it's caught up.
    held: bool,
    /// Whether an update it streamed in found nothing near the focus unready: what a hold waits for.
    caught_up: bool,
    stats: StreamStats,
    stats_dirty: bool,
    /// Each cell's place by its `[x, z]`, for the cells that have a shelter tile.
    shelter_places: Vec<([i32; 2], u32)>,
}

impl<P> Streamer<P> {
    /// A streamer over `zone`, with nothing placed. The zone's cells load as soon as it has.
    #[must_use]
    pub fn new(zone: Handle<Zone>, settings: StreamSettings) -> Self {
        debug_assert!(settings.activate <= settings.load && settings.load < settings.release);
        Self {
            zone,
            settings,
            built: None,
            reloads: 0,
            pack_changes: 0,
            places: Vec::new(),
            pending: Vec::new(),
            scanned: None,
            scanned_ahead: [None; AHEAD],
            unbudgeted: false,
            held: false,
            caught_up: false,
            stats: StreamStats::default(),
            stats_dirty: true,
            shelter_places: Vec::new(),
        }
    }

    /// The shelter tile of the cell at `coord` (in the zone's grid), if it has one and it's in (M6 W6): asked for
    /// with the cell's meshes and let go of with them, or by the cell's square if it holds nothing else.
    #[must_use]
    pub fn shelter_tile<'a>(
        &self,
        coord: [i32; 2],
        server: &'a AssetServer,
    ) -> Option<&'a ArchivedShelterTile> {
        let index = self.shelter_places.binary_search_by(|(at, _)| at.cmp(&coord)).ok()?;
        let place = &self.places[self.shelter_places[index].1 as usize];
        let handle = place.shelter_handle.as_ref()?;
        (server.state(handle) == LoadState::Ready).then(|| server.get(handle)).flatten()
    }

    /// Holds the streamer where it is, or lets it go (see the [module docs](self#held)). Held, an update
    /// asks for, places and removes nothing and takes no time but its own stats', once an update has streamed
    /// and found nothing near the focus unready; till then it streams as it would. Let go, it looks again at the
    /// next update's focus before another hold takes, even if nothing held it: so a run that starts over says that
    /// the focus may have jumped.
    pub fn hold(&mut self, held: bool) {
        if !held {
            // Held again before that update, it looks first too: what it caught up with was an earlier focus.
            self.caught_up = false;
            if self.held {
                self.scanned = None;
            }
        }
        self.held = held;
    }

    /// The settings it streams by.
    #[must_use]
    pub fn settings(&self) -> StreamSettings {
        self.settings
    }

    /// The zone.
    #[must_use]
    pub fn zone(&self) -> &Handle<Zone> {
        &self.zone
    }

    /// What it did last frame and where it stands.
    #[must_use]
    pub fn stats(&self) -> StreamStats {
        self.stats
    }

    /// What exists, in no order.
    pub fn placed_mut(&mut self) -> impl Iterator<Item = &mut P> {
        self.places.iter_mut().flat_map(|place| place.placed.iter_mut())
    }

    /// The load screen's half: loads until the meshes of everything within the activation radius of
    /// `focus` (in the zone's space) are ready, sending what lands through `upload`, so that the next
    /// [`Self::update`] places all of them in one frame. Call with the zone ready. A mesh that doesn't
    /// load shows in [`StreamStats::failed`] with a warning, like any other. If the zone has
    /// changed while old entities still exist, this returns without preloading: call the hosted
    /// [`Self::update`] to remove/rebuild the old version, then preload the replacement.
    pub fn preload(
        &mut self,
        focus: [f32; 3],
        server: &mut AssetServer,
        mut upload: impl FnMut(Upload<'_>) -> Result<(), UploadError>,
    ) {
        profiling::scope!("Streamer::preload");
        if !self.settled_on_zone(server) {
            return;
        }
        self.rescan([focus[0], focus[2]], [None; AHEAD]);
        // Every place asked for before any is waited for, so their reads and decodes run together on the
        // workers rather than one place after another on the caller's thread (M4 H8).
        for place in &mut self.places {
            if place.want == Want::Active && matches!(place.meshes, Meshes::None | Meshes::Asking(_)) {
                ask(place, server, LoadPriority::Critical, usize::MAX);
            }
        }
        for place in &mut self.places {
            if place.want != Want::Active {
                continue;
            }
            if let Meshes::Loading(loads) = &place.meshes {
                let finished: Result<(), _> =
                    loads.meshes.iter().try_for_each(|handle| server.finish(handle, &mut upload)).and_then(
                        |()| loads.scatter.iter().try_for_each(|handle| server.finish(handle, &mut upload)),
                    );
                match finished {
                    Ok(()) => take_loaded(place),
                    Err(error) => {
                        tracing::warn!(target: LOG_TARGET, place = place.index, scatter = ?place.scatter, %error, "a place's meshes didn't load");
                        place.meshes = Meshes::Failed;
                    }
                }
            }
        }
        self.unbudgeted = true;
    }

    /// Brings in the meshes of everything within the activation radius of `focus`, in the zone's space, and
    /// places nothing: a zone that may come next, ahead of anyone arriving (M3 W4). Call it each frame with
    /// the zone asked for. **Within budgets:** it asks at [`LoadPriority::Prefetch`], for at most
    /// [`StreamBudget::entities`] meshes a frame, and holds off asking while meshes fill nine tenths of what
    /// the server has for them, so a hub's next zone can't push out what's on screen. `hurried`, under a wipe
    /// with someone waiting, it asks at once and at [`LoadPriority::High`]. What it has held is what
    /// [`Self::update`] goes on from, once it's the one on stage.
    pub fn prefetch(&mut self, focus: [f32; 3], server: &mut AssetServer, hurried: bool) {
        profiling::scope!("Streamer::prefetch");
        if !self.settled_on_zone(server) {
            return;
        }
        let focus = [focus[0], focus[2]];
        if self.scanned != Some(focus) || self.scanned_ahead.iter().any(Option::is_some) {
            self.rescan(focus, [None; AHEAD]);
        }
        let mut left = if hurried { usize::MAX } else { self.settings.budget.entities as usize };
        let room =
            hurried || server.in_use(AssetKind::Mesh) < server.budgets().resident(AssetKind::Mesh) / 10 * 9;
        let priority = if hurried { LoadPriority::High } else { LoadPriority::Prefetch };
        // Nearest first. Keep polling in-flight loads after the request budget runs out.
        for &index in &self.pending {
            let place = &mut self.places[index as usize];
            if place.want != Want::Active {
                continue;
            }
            if matches!(place.meshes, Meshes::None | Meshes::Asking(_)) && room && left > 0 {
                left -= ask(place, server, priority, left);
            }
            poll_loading(place, server);
        }
    }

    /// Whether everything [`Self::prefetch`] went for has landed, or can't: nothing about arriving waits.
    #[must_use]
    pub fn near_is_loaded(&self) -> bool {
        self.scanned.is_some()
            && self.pending_active().all(|place| matches!(place.meshes, Meshes::Loaded(_) | Meshes::Failed))
    }

    /// After a scan, active places outside `pending` are settled, so their loads have also finished.
    /// Preloading can finish a pending place before the next update takes it off the list.
    fn pending_active(&self) -> impl Iterator<Item = &StreamPlace<P>> {
        self.pending
            .iter()
            .map(|&index| &self.places[index as usize])
            .filter(|place| place.want == Want::Active)
    }

    /// Whether it has scanned its zone, which it does at its first update once the zone is ready, or at a preload
    /// or a prefetch; its counts of what's in reach ([`StreamStats::unready`] among them) mean nothing before, and
    /// a preload's or a prefetch's scan doesn't count `unready` either: only an update does.
    #[must_use]
    pub fn scanned(&self) -> bool {
        self.scanned.is_some()
    }

    /// Whether what stands within the activation radius has been placed, or can't be: a zone's first cells
    /// are in, and a wipe can lift. Nothing else need have landed.
    #[must_use]
    pub fn first_cells_in(&self) -> bool {
        self.scanned.is_some() && self.pending_active().all(StreamPlace::settled)
    }

    /// Loads until what the streamer holds is ready again, sending it through `upload`: a new renderer's
    /// load screen, as what's placed draws meshes it doesn't have yet. What doesn't load is warned of,
    /// and stays placed with whatever the app gives it.
    pub fn finish_held(
        &mut self,
        server: &mut AssetServer,
        mut upload: impl FnMut(Upload<'_>) -> Result<(), UploadError>,
    ) {
        profiling::scope!("Streamer::finish_held");
        for place in &self.places {
            if let Meshes::Loaded(loads) = &place.meshes {
                for handle in &loads.meshes {
                    if let Err(error) = server.finish(handle, &mut upload) {
                        tracing::warn!(target: LOG_TARGET, place = place.index, %error, "a place's mesh didn't reload");
                    }
                }
            }
        }
    }

    /// Does this frame's work for a focus at `focus`, in the zone's space: anything from nothing to the
    /// budget's worth, and always one thing placed and one removed if any is waiting, so a tiny budget
    /// is slow rather than stuck. Allocates only for places that change.
    pub fn update<H: CellHost<Placed = P>>(
        &mut self,
        focus: [f32; 3],
        server: &mut AssetServer,
        host: &mut H,
    ) {
        self.update_ahead(focus, &[], server, host);
    }

    /// As [`Self::update`], with `ahead` streamed as the focus is: where the view will be soon, a cut's
    /// eye above all, so that its places are there when it is (see the [module docs](self)). Past
    /// [`AHEAD`] of them, the rest are left out.
    pub fn update_ahead<H: CellHost<Placed = P>>(
        &mut self,
        focus: [f32; 3],
        ahead: &[[f32; 3]],
        server: &mut AssetServer,
        host: &mut H,
    ) {
        profiling::scope!("Streamer::update");
        let stopwatch = Stopwatch::start();
        self.stats.placed = 0;
        self.stats.removed = 0;
        self.stats.asked = 0;
        self.stats.scatter_placed = 0;
        self.stats.scatter_removed = 0;
        // A hold waits for what the focus can't do without: until an update has streamed and found nothing near
        // the focus unready, it streams as it would, as for a fight that starts while its zone is coming in.
        let held = self.held && self.caught_up;
        self.stats.held = held;
        if held {
            self.stats.held_frames += 1;
        } else if self.settled_on_zone_hosted(server, host) {
            let focus = [focus[0], focus[2]];
            let mut asked = [None; AHEAD];
            for (slot, point) in asked.iter_mut().zip(ahead) {
                *slot = Some([point[0], point[2]]);
            }
            let near = self.settings.activate * self.settings.activate / 1024.0;
            let apart = |from: [f32; 2], to: [f32; 2]| {
                let (x, z) = (from[0] - to[0], from[1] - to[1]);
                x * x + z * z > near
            };
            let moved = self.scanned.is_none_or(|scanned| apart(focus, scanned))
                || asked.iter().zip(&self.scanned_ahead).any(|pair| match pair {
                    (Some(point), Some(scanned)) => apart(*point, *scanned),
                    (None, None) => false,
                    _ => true,
                });
            // A scatter-only cook keeps the zone generation and the number of placed items.
            // While held, defer this check along with all placement until the first free update.
            if self.reloads != server.reload_count() {
                self.reloads = server.reload_count();
                for place in self.places.iter_mut().rev().take_while(|place| place.scatter.is_some()) {
                    if !place.placed.is_empty()
                        && let Meshes::Loaded(loads) = &place.meshes
                        && let Some(handle) = &loads.scatter
                        && place.scatter_version != Some(server.generation(handle))
                    {
                        place.scatter_version = None;
                        self.scanned = None;
                    }
                }
            }
            if moved || self.scanned.is_none() {
                self.rescan(focus, asked);
            }
            self.work(&stopwatch, server, host);
            self.count_unready();
            self.caught_up = self.stats.unready == 0;
        }
        self.publish(&stopwatch);
    }

    /// [`StreamStats::unready`]: only a waiting place can be one, since the focus asks all of them to be
    /// active.
    fn count_unready(&mut self) {
        let activate = self.settings.activate;
        let places = &self.places;
        let unready = self
            .pending
            .iter()
            .map(|&index| &places[index as usize])
            .filter(|place| {
                place.shown <= activate
                    && (place.placed.len() < place.items as usize || place.replacing_scatter())
                    && !matches!(place.meshes, Meshes::Failed)
            })
            .count();
        self.stats.unready = unready as u32;
        self.stats.unready_frames += u64::from(unready > 0);
    }

    /// Takes everything down at once and lets go of what it holds, the zone's handle aside: a zone
    /// leaving (a wipe hides this, M3 W4). A streamer can go on after this, from nothing.
    pub fn clear<H: CellHost<Placed = P>>(&mut self, host: &mut H) {
        profiling::scope!("Streamer::clear");
        for place in &mut self.places {
            for placed in place.placed.drain(..) {
                host.remove(placed);
                self.stats.total_removed += 1;
            }
            place.meshes = Meshes::None;
        }
        self.places.clear();
        self.shelter_places.clear();
        self.pending.clear();
        self.built = None;
        self.caught_up = false;
        self.scanned = None;
        self.scanned_ahead = [None; AHEAD];
        self.unbudgeted = false;
        self.stats_dirty = true;
        self.stats.places = 0;
        self.stats.active = 0;
        self.stats.loading = 0;
        self.stats.loaded = 0;
        self.stats.failed = 0;
        self.stats.pending = 0;
        self.stats.entities = 0;
        self.stats.scatter_sets = 0;
    }

    /// Takes everything down and gives up the zone's handle, which the caller may want to last no longer
    /// than its pack.
    pub fn close<H: CellHost<Placed = P>>(mut self, host: &mut H) {
        self.clear(host);
    }

    /// Whether the zone can be read now, with `places` made from its version, for code that has no host
    /// yet as nothing can have been placed.
    fn settled_on_zone(&mut self, server: &mut AssetServer) -> bool {
        let Some(generation) = ready_generation(&self.zone, server) else {
            return false;
        };
        if self.built != Some(generation) {
            // Preloading has no host with which to remove an older version's entities.
            // Let the next hosted update rebuild it before another preload is attempted.
            if self.places.iter().any(|place| !place.placed.is_empty()) {
                return false;
            }
            self.build(generation, server);
        }
        self.retry_failed(server);
        true
    }

    /// Whether the zone can be read now, with `places` made from its version: a new version takes down
    /// whatever the old one placed, as its cells' indices and items mean something else now.
    fn settled_on_zone_hosted<H: CellHost<Placed = P>>(
        &mut self,
        server: &mut AssetServer,
        host: &mut H,
    ) -> bool {
        let Some(generation) = ready_generation(&self.zone, server) else {
            return false;
        };
        if self.built != Some(generation) {
            self.clear(host);
            self.build(generation, server);
        }
        self.retry_failed(server);
        true
    }

    /// Lets the failed places be asked for again once a pack has changed, and asks for the shelter tiles no pack held:
    /// it may hold what they lacked, with the zone the same.
    fn retry_failed(&mut self, server: &mut AssetServer) {
        if self.pack_changes == server.pack_changes() {
            return;
        }
        self.pack_changes = server.pack_changes();
        for place in &mut self.places {
            match place.meshes {
                Meshes::Failed => {
                    place.meshes = Meshes::None;
                    place.shelter_handle = None;
                    self.scanned = None;
                }
                // Its tile never held it back, so nothing else asks for it again.
                Meshes::Loading(_) | Meshes::Loaded(_) => ask_shelter(place, server, LoadPriority::Normal),
                Meshes::None | Meshes::Asking(_) => {}
            }
        }
    }

    fn build(&mut self, generation: u32, server: &AssetServer) {
        let zone = &server.get(&self.zone).expect("the zone is ready").presentation;
        let (proxies, far) = (self.settings.proxies, self.settings.far);
        let backdrop = (zone.backdrop.as_ref().filter(|_| self.settings.backdrop))
            .map(|contents| StreamPlace::new(BACKDROP, contents, zone, proxies, far));
        let cells = zone
            .cells
            .iter()
            .enumerate()
            .map(|(index, cell)| StreamPlace::new(index as u32, &cell.contents, zone, proxies, far));
        self.places = backdrop.into_iter().chain(cells).collect();
        let cell_size = zone.cell_size.to_native();
        // Each cell's shelter tile (M6 W6), by its cell.
        self.shelter_places.clear();
        if let Some(shelter) = zone.shelter.as_ref() {
            for (index, place) in self.places.iter_mut().enumerate() {
                if place.index == BACKDROP {
                    continue;
                }
                let cell = &zone.cells[place.index as usize];
                let coord = [cell.coord[0].to_native(), cell.coord[1].to_native()];
                place.shelter = shelter.tile_of(coord);
                if place.shelter.is_some() {
                    self.shelter_places.push((coord, index as u32));
                }
            }
            self.shelter_places.sort_unstable();
            // The rest are of cells the zone doesn't list, each a place of its own. Older cooks name none.
            let own = self.shelter_places.len();
            for (index, cell) in shelter.cells.iter().enumerate() {
                let coord = cell.coord.each_ref().map(|value| value.to_native());
                if self.shelter_places[..own].binary_search_by(|(at, _)| at.cmp(&coord)).is_err() {
                    self.shelter_places.push((coord, self.places.len() as u32));
                    self.places.push(StreamPlace::shelter(index as u32, coord, cell.tile, cell_size));
                }
            }
            self.shelter_places.sort_unstable();
        }
        let sets = zone.foliage.as_ref().into_iter().flat_map(|foliage| foliage.cells.iter()).enumerate();
        let scatter = sets.map(|(index, cell)| {
            let coord = cell.coord.each_ref().map(|value| value.to_native());
            StreamPlace::scatter(index as u32, coord, cell.scatter, cell_size)
        });
        self.places.extend(scatter);
        self.places.extend(StreamPlace::props(zone));
        self.pending = Vec::with_capacity(self.places.len());
        self.stats_dirty = true;
        self.built = Some(generation);
        self.caught_up = false;
        self.scanned = None;
        self.scanned_ahead = [None; AHEAD];
    }

    /// Goes by a focus at `focus` and the points asked `ahead`: each place's distance from the nearest and
    /// what that asks of it, and the work that makes, nearest first.
    fn rescan(&mut self, focus: [f32; 2], ahead: [Option<[f32; 2]>; AHEAD]) {
        profiling::scope!("Streamer::rescan");
        self.stats_dirty = true;
        self.scanned = Some(focus);
        self.scanned_ahead = ahead;
        let StreamSettings { activate, load, release, .. } = self.settings;
        self.pending.clear();
        for (index, place) in self.places.iter_mut().enumerate() {
            let from = |point: [f32; 2]| {
                if place.index == BACKDROP || place.index == PROPS {
                    return 0.0;
                }
                let past = |axis: usize| {
                    (place.least[axis] - point[axis]).max(point[axis] - place.most[axis]).max(0.0)
                };
                let (x, z) = (past(0), past(1));
                (x * x + z * z).sqrt()
            };
            place.shown = from(focus);
            place.distance =
                ahead.iter().flatten().fold(place.shown, |nearest, &point| nearest.min(from(point)));
            place.want = match place.distance {
                distance if distance <= activate => Want::Active,
                distance if distance <= load => Want::Loaded,
                distance if distance <= release => Want::Keep,
                _ => Want::Nothing,
            };
            // A partial prefetch only holds inputs for the entrance it's bringing in.
            if place.want != Want::Active && matches!(place.meshes, Meshes::Asking(_)) {
                place.meshes = Meshes::None;
                place.shelter_handle = None;
            }
            // Coming back tries a failed place again.
            if place.want == Want::Nothing && matches!(place.meshes, Meshes::Failed) {
                place.meshes = Meshes::None;
                place.shelter_handle = None;
            }
            if !place.settled() {
                self.pending.push(index as u32);
            }
        }
        let places = &self.places;
        self.pending
            .sort_unstable_by(|&a, &b| places[a as usize].distance.total_cmp(&places[b as usize].distance));
    }

    /// Goes through the waiting places, in the order that hides the most: what's asked for, what's
    /// landed, what's near, then what's far.
    fn work<H: CellHost<Placed = P>>(
        &mut self,
        stopwatch: &Stopwatch,
        server: &mut AssetServer,
        host: &mut H,
    ) {
        self.stats_dirty |= !self.pending.is_empty();
        let budget = self.settings.budget;
        let unbudgeted = std::mem::take(&mut self.unbudgeted);
        let spent =
            |count: u32| !unbudgeted && (count >= budget.entities || budget.time_spent(stopwatch.elapsed()));

        // Asking costs a little: a slot and a read queued, for each mesh. Always one place, as with entities.
        let mut asked = 0;
        for &index in &self.pending {
            let place = &mut self.places[index as usize];
            if place.want >= Want::Loaded && matches!(place.meshes, Meshes::None | Meshes::Asking(_)) {
                let priority =
                    if place.want == Want::Active { LoadPriority::High } else { LoadPriority::Normal };
                ask(place, server, priority, usize::MAX);
                asked += 1;
                if !unbudgeted && asked >= 1 && budget.time_spent(stopwatch.elapsed()) {
                    break;
                }
            }
        }
        self.stats.asked = asked;
        self.stats.total_asked += u64::from(asked);
        for &index in &self.pending {
            poll_loading(&mut self.places[index as usize], server);
        }

        let whole = server.get(&self.zone).expect("the zone is ready");
        let zone = &whole.presentation;
        let (mut count, mut scatter_placed, mut replaced) = (0, 0, 0);
        'placing: for &index in &self.pending {
            let place = &mut self.places[index as usize];
            let replace = place.want != Want::Nothing && place.replacing_scatter();
            if (place.want != Want::Active && !replace) || !matches!(place.meshes, Meshes::Loaded(_)) {
                continue;
            }
            if let (Some((_, coord)), Meshes::Loaded(loads)) = (place.scatter, &place.meshes) {
                if place.placed.is_empty() || replace {
                    if count > 0 && spent(count) {
                        break 'placing;
                    }
                    let handle = loads.scatter.as_ref().expect("a scatter place has a set");
                    let set = server.get(handle).expect("a loaded scatter place's set is ready");
                    let placed = match place.placed.pop() {
                        Some(old) => {
                            replaced += 1;
                            host.replace_scatter(old, coord, set)
                        }
                        None => host.place_scatter(coord, set),
                    };
                    place.placed.push(placed);
                    place.scatter_version = Some(server.generation(handle));
                    count += 1;
                    scatter_placed += 1;
                }
                continue;
            }
            // Nothing to place, and a shelter place has no contents to look in.
            if place.placed.len() == place.items as usize {
                continue;
            }
            if place.index == PROPS {
                while place.placed.len() < place.items as usize {
                    if count > 0 && spent(count) {
                        break 'placing;
                    }
                    // Both halves list them in one order, which the zone was checked for.
                    let item = place.placed.len();
                    place.placed.push(host.place_prop(&whole.simulation.props[item], &zone.props[item]));
                    count += 1;
                }
                continue;
            }
            let contents = place.contents(zone);
            while place.placed.len() < place.items as usize {
                if count > 0 && spent(count) {
                    break 'placing;
                }
                let item = place.placed.len();
                let placed = match place.proxy.filter(|_| item + 1 == place.items as usize) {
                    Some(proxy) => host.place_mesh(
                        proxy,
                        Mat4::IDENTITY,
                        Some(InCell { index: place.index, proxy: true }),
                    ),
                    None => {
                        let cell =
                            (place.index != BACKDROP).then_some(InCell { index: place.index, proxy: false });
                        let effects = place.effects.clone();
                        place_item(item, cell, contents, place.kept.as_deref(), effects, zone, host)
                    }
                };
                place.placed.push(placed);
                count += 1;
            }
        }
        self.stats.placed = count;
        self.stats.total_placed += u64::from(count);
        self.stats.scatter_placed = scatter_placed;

        let (mut removed, mut scatter_removed) = (0, 0);
        'removing: for &index in self.pending.iter().rev() {
            let place = &mut self.places[index as usize];
            if place.want != Want::Nothing {
                continue;
            }
            while !place.placed.is_empty() {
                if removed > 0 && spent(count + removed) {
                    break 'removing;
                }
                host.remove(place.placed.pop().expect("not empty"));
                removed += 1;
                scatter_removed += u32::from(place.scatter.is_some());
            }
            place.meshes = Meshes::None;
            place.shelter_handle = None;
        }
        self.stats.removed = removed + replaced;
        self.stats.scatter_removed = scatter_removed + replaced;
        self.stats.total_removed += u64::from(removed + replaced);

        let places = &self.places;
        self.pending.retain(|&index| !places[index as usize].settled());
    }

    fn publish(&mut self, stopwatch: &Stopwatch) {
        let stats = &mut self.stats;
        if std::mem::take(&mut self.stats_dirty) {
            stats.places = self.places.len() as u32;
            (stats.active, stats.loading, stats.loaded, stats.failed) = (0, 0, 0, 0);
            stats.entities = 0;
            stats.scatter_sets = 0;
            for place in &self.places {
                stats.entities += place.placed.len() as u32;
                stats.scatter_sets += u32::from(place.scatter.is_some() && !place.placed.is_empty());
                match &place.meshes {
                    Meshes::None => {}
                    Meshes::Asking(_) | Meshes::Loading(_) => stats.loading += 1,
                    Meshes::Failed => stats.failed += 1,
                    Meshes::Loaded(_) if place.placed.len() == place.items as usize => stats.active += 1,
                    Meshes::Loaded(_) => stats.loaded += 1,
                }
            }
            stats.pending = self.pending.len() as u32;
        }
        // Include accounting and readiness polling in the reported update, even when idle.
        let time = stopwatch.elapsed();
        stats.time = time;
        stats.peak_time = stats.peak_time.max(time);
        if time > Duration::from_micros(u64::from(self.settings.budget.micros)) {
            stats.over_budget_frames += 1;
        }
    }
}

/// The zone's version, if it can be read.
fn ready_generation(zone: &Handle<Zone>, server: &AssetServer) -> Option<u32> {
    (server.state(zone) == LoadState::Ready).then(|| server.generation(zone))
}

/// Asks for up to `limit` more meshes (or a scatter set) and returns the allowance used.
fn ask<P>(
    place: &mut StreamPlace<P>,
    server: &mut AssetServer,
    priority: LoadPriority,
    limit: usize,
) -> usize {
    ask_shelter(place, server, priority);
    let mut meshes = match std::mem::replace(&mut place.meshes, Meshes::None) {
        Meshes::None => Vec::new(),
        Meshes::Asking(meshes) => meshes,
        _ => unreachable!("only unasked places or unfinished requests"),
    };
    // A scatter place has one set and no meshes. A mesh place can take many frames.
    let remaining = &place.mesh_ids[meshes.len()..];
    let mut asked = 0;
    let loads = (|| -> Result<Loads, LoadError> {
        for &id in remaining.iter().take(limit) {
            asked += 1;
            meshes.push(server.load_with(id, priority)?);
        }
        let scatter = if let Some((id, _)) = place.scatter {
            asked += 1;
            Some(server.load_with(id, priority)?)
        } else {
            None
        };
        Ok(Loads { meshes, scatter })
    })();
    place.meshes = match loads {
        Ok(loads) if loads.meshes.len() < place.mesh_ids.len() => Meshes::Asking(loads.meshes),
        Ok(loads) => Meshes::Loading(loads),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, place = place.index, scatter = ?place.scatter, %error, "a place's meshes aren't in any pack");
            Meshes::Failed
        }
    };
    asked
}

/// Asks for its shelter tile beside its meshes (M6 W6), if it has one and doesn't hold it. It never holds them back: a
/// tile that isn't in any pack is open sky.
fn ask_shelter<P>(place: &mut StreamPlace<P>, server: &mut AssetServer, priority: LoadPriority) {
    let Some(id) = place.shelter.filter(|_| place.shelter_handle.is_none()) else { return };
    match server.load_with(id, priority) {
        Ok(handle) => place.shelter_handle = Some(handle),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, place = place.index, tile = %id, %error, "a cell's shelter isn't in any pack");
        }
    }
}

/// Moves a place on, if what it asked for has all landed, or some of it can't.
fn poll_loading<P>(place: &mut StreamPlace<P>, server: &AssetServer) {
    let Meshes::Loading(loads) = &place.meshes else { return };
    let mut ready = true;
    let mut failure = None;
    let meshes = loads.meshes.iter().map(|handle| server.state(handle));
    for state in meshes.chain(loads.scatter.iter().map(|handle| server.state(handle))) {
        match state {
            LoadState::Ready => {}
            LoadState::Failed(error) => {
                failure = Some(error);
                break;
            }
            _ => ready = false,
        }
    }
    if let Some(error) = failure {
        tracing::warn!(target: LOG_TARGET, place = place.index, scatter = ?place.scatter, %error, "a place's meshes didn't load");
        place.meshes = Meshes::Failed;
    } else if ready {
        take_loaded(place);
    }
}

/// Moves a place whose meshes are ready on.
fn take_loaded<P>(place: &mut StreamPlace<P>) {
    if let Meshes::Loading(loads) = std::mem::replace(&mut place.meshes, Meshes::None) {
        place.meshes = Meshes::Loaded(loads);
    }
}

/// Places item `item` of `contents`, cell `cell`'s or the backdrop's: its whole mesh, its instances (those `kept`,
/// where some are left out), its lights, then its `effects`. Its proxy, last, is placed by the caller.
fn place_item<H: CellHost>(
    mut item: usize,
    cell: Option<InCell>,
    contents: &ArchivedPlaceContents,
    kept: Option<&[u32]>,
    effects: std::ops::Range<usize>,
    zone: &ArchivedZonePresentation,
    host: &mut H,
) -> H::Placed {
    if let Some(&mesh) = contents.mesh.as_ref() {
        if item == 0 {
            // Its vertices are in the zone's space.
            return host.place_mesh(mesh, Mat4::IDENTITY, cell);
        }
        item -= 1;
    }
    let instances = contents.instances();
    let placed = kept.map_or(instances.len(), <[u32]>::len);
    if item < placed {
        let index = kept.map_or(instances.start + item, |kept| kept[item] as usize);
        let instance = &zone.instances[index];
        return match zone.floats(index) {
            Some(floats) => host.place_floating(instance.mesh, instance.transform(), cell, floats),
            None => host.place_mesh(instance.mesh, instance.transform(), cell),
        };
    }
    item -= placed;
    let lights = contents.lights();
    if item < lights.len() {
        let index = lights.start + item;
        return host.place_light(&zone.lights[index], zone.beam_of(index));
    }
    host.place_effect(&zone.effects[effects.start + item - lights.len()])
}

#[cfg(test)]
mod tests;
