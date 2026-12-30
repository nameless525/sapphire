//! The zone document (`.zone.ron`): a stage, written by hand or by the editor.
//!
//! ```ron
//! (
//!     type: "sapphire::zone::ZoneDocument",
//!     version: 3,
//!     data: (
//!         grid: (cell_size: 32.0),
//!         placements: [
//!             // A prefab: an assembly, by its sidecar's ID. Its geometry joins its cell's mesh, and the
//!             // zone's collider `crate_0` stands for it.
//!             (id: "3fa91c07", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (4.0, 0.0, -9.0), turn: 30.0, colliders: ["crate_0"]),
//!             // With a transform and a material swapped for this placement, and a name for its ID.
//!             (
//!                 id: "gate_crate",
//!                 prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f",
//!                 at: (40.0, 0.0, -9.0),
//!                 rotation: Some((0.0, 45.0, 10.0)),
//!                 scale: (1.2, 1.2, 1.2),
//!                 materials: {"timber": "35094271-5e44-4a97-aab3-817227b49287"},
//!             ),
//!             // Open land stays for as long as the zone does.
//!             (id: "b27e0d54", prefab: "9df1c80b-9d2d-4100-a6cc-a16331f57cb5", backdrop: true),
//!         ],
//!         // Meshes drawn on their own: what sways about its own origin, what's far away.
//!         instances: [(id: "8c5d4e21", mesh: "e94f690f-38e2-4630-aeb3-4d34d06fc233", at: (-15.6, 0.0, -15.4), turn: 20.0)],
//!         lights: [(id: "e0a4f6b9", position: (0.3, 2.4, -35.4), color: (1.0, 0.7, 0.4), intensity: 6.0, range: 9.0, at_night: true)],
//!         probes: Some("44f04da1-31ba-4d3f-9e65-3e38a30fff43"),
//!         // Where its reflections are baked from (the `reflections` module), each with the box they're
//!         // corrected against.
//!         reflections: [(name: "gate", position: (3.2, 1.6, -20.0), parallax: (min: (-6.0, 0.0, -30.0), max: (12.0, 9.0, -10.0)))],
//!         day: Some("../lookdev/lookdev_day.ron"),
//!         rigs: Some("../lookdev/lookdev_light_rigs.ron"),
//!         // Its own sky, and its air (the `look` module): what it looks like as itself, after a trip too.
//!         sky: Some("5d1c7a2e-90b4-4e3f-8c61-2a7f0d9b4e15"),
//!         wind: Some((direction: (0.94, 0.0, 0.33), strength: 0.6, gustiness: 0.3)),
//!         weather: Some((wetness: 0.7, puddles: 0.4)),
//!         fog: Some((density: 1.6, height_base: Some(-0.5))),
//!         // Its weather (the `weather` module): when each state shows, and where a place has its own.
//!         weather_plan: Some((
//!             states: "../../weather/presets.weather.ron",
//!             schedule: [(from: 0.0, states: [(state: "clear", weight: 3), (state: "mist")]), (from: 12.0, states: [(state: "rain")])],
//!             regions: [(name: "peak", position: (0.0, 80.0, -60.0), shape: Ellipsoid(radii: (40.0, 20.0, 40.0), yaw: 30.0), state: "snow")],
//!         )),
//!         colliders: Some("0aec06e8-ef8a-4f60-8dce-1e159cc277fa"),
//!         navigation: Some((min: (-64.0, -64.0), max: (64.0, 64.0))),
//!         spawners: [
//!             (name: "player_start", position: (0.0, 0.0, 3.0), yaw_degrees: 180.0, spawns: "player"),
//!             (name: "gate_guard", position: (3.2, 0.0, -20.0), spawns: "warrior", patrol: "gate_walk"),
//!         ],
//!         triggers: [(name: "gate", position: (3.2, 1.0, -18.0), volume: Box(half_extents: (3.0, 2.0, 1.0)), event: "gate_entered")],
//!         checkpoints: [(name: "gate_steps", position: (3.2, 0.0, -14.0), yaw_degrees: 180.0, volume: Sphere(radius: 2.0))],
//!         splines: [
//!             (name: "street_rail", points: [(3.2, 2.0, -20.0), (3.2, 2.5, -40.0), (3.2, 3.0, -60.0)]),
//!             (name: "gate_walk", points: [(3.2, 0.0, -20.0), (3.2, 0.0, -30.0), (9.0, 0.0, -30.0)], closed: true),
//!         ],
//!         // Where it leads. A trigger whose `event` is `to_market` is its door.
//!         exits: [(name: "to_market", to: "e8c21831-7d98-4a79-b592-912b806cf3e2", arrive: "player_start", prefetch: true)],
//!         // Its lakes, rivers and sea (the `water` module), which the simulation asks where the water is.
//!         water: [(name: "well_pool", shape: Lake(outline: [(-2.0, -2.0), (2.0, -2.0), (2.0, 2.0), (-2.0, 2.0)], height: -0.4))],
//!         // Where its sound takes a reverb (the `rooms` module): the listener's room chooses.
//!         rooms: [(name: "gatehouse", position: (3.2, 2.0, -20.0), volume: Box(half_extents: (3.0, 2.0, 2.0)), reverb: "shelter", fade: 0.4)],
//!         // What grows on it (the `foliage` module): placed by its rules into a scatter set per cell.
//!         foliage: Some("6c1d2e3f-4a5b-4c6d-8e7f-90a1b2c3d4e5"),
//!         // Places with a look of their own (the `atmosphere` module): a partial day over the zone's, by the camera.
//!         volumes: [(id: "71d2c8af", name: "gate_hall", position: (3.2, 2.0, -20.0), shape: Box(half_extents: (3.0, 2.0, 2.0)), look: "../../looks/biomes/interior_warm_day.ron", blend: 1.5)],
//!         // Spheres of local air (the `wind_volumes` module): a draught, a vortex or a burst in the wind field.
//!         wind_volumes: [(id: "c2a90e14", name: "gate_draught", position: (3.2, 2.0, -24.0), shape: Sphere(radius: 6.0), kind: Directional(velocity: (0.0, 0.0, -1.5)))],
//!         // Local fog (the `fog_volumes` module): a density inside a shape, added to the frame's fog along each view ray.
//!         fog_volumes: [(id: "5e01b7c2", name: "moat_mist", position: (0.0, 0.5, -28.0), shape: Box(half_extents: (12.0, 2.0, 3.0)), density: 0.06, falloff: 0.4, edge: 1.5)],
//!         // What the ground is made of (the `surfaces` module): what a footstep's cue switches on, and how a foot marks it.
//!         surfaces: Some((kinds: [(name: "stone"), (name: "grass", print: Some((shape: 1, shade: (0.85, 0.9, 0.8), lifetime: 20.0)))], colliders: [(collider: "crate_0", surface: "stone")])),
//!         // What its places sound like on their own (the `sounds` module): looped emitters, beds over places and scatterers of one-shots.
//!         sounds: Some((beds: [(name: "gate_wind", position: (3.2, 4.0, -20.0), shape: Sphere(radius: 12.0), edge: 6.0, cue: "4a1c2f0e-0b6d-4d43-9a57-3c41e6a8b201")])),
//!         // Effects the world plays while their cells are in (the `effects` module): embers over the gate's brazier.
//!         effects: [(id: "5b0e7a13", effect: "ember_drift", position: (3.2, 1.1, -20.0), looped: true)],
//!         // Crates and barrels the simulation moves (the `props` module), each of a kind with a document of its own.
//!         props: [(name: "gate_crate", kind: "../../props/crate.prop.ron", position: (2.0, 0.4, -18.0), turn: 15.0)],
//!     ),
//! )
//! ```
//!
//! [`ZoneDocument::check`] names the field of everything wrong (`spawners[2].yaw_degrees`), and unknown
//! fields are errors. Everything is plain and reflected, so the editor can edit a document by a
//! reflection path (`placements[3].at[1]`) and splice the text.
//!
//! **Stable IDs:** a spawner's, trigger's, checkpoint's, spline's, exit's or prop's name is its identity. Its ID
//! is the name's hash ([`Name`]), which no other entry's addition or order can change, so a replay and
//! a save can name it. A placement, an instance, a light, an atmosphere volume, a wind volume or a placed effect has
//! an `id` instead (M6 T8a, version 2): unique across those lists, made on insert, what an editor selects it by however the
//! lists shift. Changing an ID leaves the simulation digest alone. A flickering light's ID seeds its
//! presentation phase, so renaming it changes the cooked pack (see [`ids`]).
//!
//! **Rotation:** a placement or an instance turns by `turn`, degrees about +Y, or by `rotation`, degrees about
//! each of the zone's axes ([`orientation`]), never both.
//!
//! **Patrols:** a spawner's `patrol` names one of the zone's splines, and what spawns there walks its points
//! in order, turning back at the end of an open one. A new patrol is a spline and a line on a spawner. Its
//! points go in the simulation's half of the cooked zone, and a cook holds each to the navmesh, so a point
//! off it or cut off from the one before fails by its field: the pipeline's `zone` module has that.
//!
//! **Prefabs** are resolved at cook, so nothing about them reaches the runtime: the pipeline's `zone`
//! module has what a prefab is. `day`, `rigs`, each atmosphere volume's `look` and each prop's `kind` are paths from this
//! document's directory, since those documents are no asset kind: the cook checks them and holds their text in
//! the zone, or, of a prop's kind, what it says.

use std::collections::{BTreeMap, BTreeSet};

use bevy_reflect::Reflect;
use glam::{Mat4, Quat, Vec3};
use sapphire_core::Name;
use sapphire_math::det;
use sapphire_reflect::{Decoder, VersionError, Versioned};
use sapphire_serialize::{AssetId, CookedError, DocumentError};
use serde::{Deserialize, Serialize};

use crate::ambient::{Ambient, ZoneAmbient};
use crate::anchors::{self, GrappleAnchor};
use crate::atmosphere::{self, AtmosphereVolume};
use crate::beams::{LightBeam, MAX_BEAMS};
use crate::cooked::{
    CookedCheckpoint, CookedExit, CookedFlicker, CookedInstance, CookedLight, CookedLightShape, CookedPatrol,
    CookedSpawner, CookedSpline, CookedTrigger, CookedVolume, CookedZoneFoliage, PlaceContents, Zone,
    ZoneCell, ZonePresentation, ZoneSimulation,
};
use crate::effects::{self, EffectPlacement};
use crate::floaters::{CookedFloater, Floats, MAX_FLOATERS};
use crate::fog_volumes::{self, ZoneFogVolume};
use crate::grid::{Bounds, Grid, MAX_COORDINATE, Place};
use crate::ids;
use crate::layers;
use crate::look::{ZoneFog, ZoneFroxels, ZoneWeather, ZoneWind};
use crate::props::{self, CookedPropLook, PropKind, ZoneProp};
use crate::reflections::{self, ReflectionProbe};
use crate::rooms::{self, ZoneRoom};
use crate::sounds::{self, ZoneSounds};
use crate::surfaces::{self, ZoneSurfaces};
use crate::terrain::{CookedTerrainField, CookedZoneTerrain};
use crate::water::{
    CookedRiver, CookedWaterSurface, CookedWaterVolume, MAX_BODIES, WaterBody, WaterKind, WaterSite,
};
use crate::weather::{self, ZoneWeatherPlan};
use crate::wind_volumes::{self, ZoneWindVolume};

/// The most entries any list of a zone may hold.
pub const MAX_ENTRIES: usize = 1 << 20;
/// The longest name or named event, in bytes.
pub const MAX_NAME: usize = 256;
/// The most points a spline may hold.
pub const MAX_SPLINE_POINTS: usize = 1 << 16;
/// The thinnest extent or radius of a trigger's volume, in metres.
pub const MIN_EXTENT: f32 = 0.001;

/// A zone document (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ZoneDocument {
    pub grid: Grid,
    /// Prefabs, whose geometry the cook merges into a mesh per cell.
    #[serde(default)]
    pub placements: Vec<Placement>,
    /// Meshes drawn on their own, activated with their cell.
    #[serde(default)]
    pub instances: Vec<Instance>,
    #[serde(default)]
    pub lights: Vec<Light>,
    /// The zone's ambient probe grid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probes: Option<AssetId>,
    /// Its reflection probes (M5 L2), which the cook bakes into an asset of the zone's own: the
    /// [`reflections`] module. At most [`reflections::MAX_PROBES`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reflections: Vec<ReflectionProbe>,
    /// A time-of-day timeline's document, from this document's directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<String>,
    /// A character light rig library's document, from this document's directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rigs: Option<String>,
    /// The sky material its sky draws with, by its sidecar's ID, in place of the app's (M5 M6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sky: Option<AssetId>,
    /// The wind its plants sway in, in place of the stage's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<ZoneWind>,
    /// How wet it is. With none, it's dry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather: Option<ZoneWeather>,
    /// Its fog over its day's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fog: Option<ZoneFog>,
    /// Its air lit in froxels (M6 V14a), as presentation alone: on a tier with froxel fog (the desktops'), the
    /// renderer lights the fog through the key light's shadows and by the local lights within 120 m of the eye, over
    /// the distance and height fog, with the share of its in-scatter the sun carries ([`ZoneFroxels`]). None, the
    /// default, builds and dispatches nothing for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub froxels: Option<ZoneFroxels>,
    /// Which weather states its sky shows, by the hour and by place (M6 W8a): the [`weather`] module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather_plan: Option<ZoneWeatherPlan>,
    /// The zone's static colliders: a `.colliders.ron` source, by its sidecar's ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colliders: Option<AssetId>,
    #[serde(default)]
    pub spawners: Vec<Spawner>,
    #[serde(default)]
    pub triggers: Vec<Trigger>,
    /// Where a walk through the zone can start again (M3 B4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checkpoints: Vec<Checkpoint>,
    /// Camera rails.
    #[serde(default)]
    pub splines: Vec<Spline>,
    /// What to bake a navmesh over. With this, a cook makes a `.snav` from `colliders` and `terrain` (M6 W12c),
    /// either of which is enough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigation: Option<ZoneNavigation>,
    /// Encounters: `.encounter.ron` sources, by their sidecars' IDs.
    #[serde(default)]
    pub encounters: Vec<AssetId>,
    /// Where this zone leads.
    #[serde(default)]
    pub exits: Vec<Exit>,
    /// Its ambient characters (M5 C10): people standing about and walking, as presentation alone, which the
    /// cook writes as an asset of the zone's own: the [`ambient`](crate::ambient) module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient: Option<ZoneAmbient>,
    /// Its lakes, rivers and sea (M6 W2): the [`water`](crate::water) module. At most
    /// [`water::MAX_BODIES`](crate::water::MAX_BODIES), and one sea.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub water: Vec<WaterBody>,
    /// Where its sound takes a reverb (M6 U5), as presentation alone: the [`rooms`] module. At
    /// most [`rooms::MAX_ROOMS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rooms: Vec<ZoneRoom>,
    /// What grows on it (M6 G1a): a `.foliage.ron` source, by its sidecar's ID, which the cook places into a
    /// scatter set per cell standing on `colliders`, as presentation alone: the [`foliage`](crate::foliage)
    /// module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foliage: Option<AssetId>,
    /// Its atmosphere volumes (M6 V1): places whose look, a partial day, lies over the zone's by the camera, as
    /// presentation alone: the [`atmosphere`] module. At most [`atmosphere::MAX_VOLUMES`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<AtmosphereVolume>,
    /// Its ground as a height field (M6 W12a): a `.terrain.ron` source, by its sidecar's ID, which the cook makes a
    /// tile a cell of for the presentation and a field of every cell's heights for the simulation: the
    /// [`terrain`](crate::terrain) module. Its cells are a whole number of 2 m steps across.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain: Option<AssetId>,
    /// Its wind volumes (M6 Y1b): spheres of local air, a draught, a vortex or a burst, which the stage's wind
    /// field takes as candidates while the zone's look is on, as presentation alone: the [`wind_volumes`] module.
    /// At most [`wind_volumes::MAX_WIND_VOLUMES`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wind_volumes: Vec<ZoneWindVolume>,
    /// Its fog volumes (M6 V2): local fog, a valley's mist or a cave's haze, each a density inside a
    /// [`ZoneShape`](crate::ZoneShape) that the frame's fog takes along every view ray through it, as
    /// presentation alone: the [`fog_volumes`] module. At most [`fog_volumes::MAX_FOG_VOLUMES`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fog_volumes: Vec<ZoneFogVolume>,
    /// What its ground is made of (M6 A6): kinds of ground, each collider's kind by its name and the terrain's, which
    /// a footstep's cue switches on and V7's prints read, as presentation alone: the [`surfaces`] module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surfaces: Option<ZoneSurfaces>,
    /// Its grapple anchors (M6 A18): points a fighter in the air grapples to and swings from, in the simulation's
    /// half: the [`anchors`] module. At most [`anchors::MAX_ANCHORS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchors: Vec<GrappleAnchor>,
    /// What its places sound like on their own (M6 U7): looped emitters at points, looped beds over places and
    /// scatterers of one-shots, each by one of the content's cues, as presentation alone: the [`sounds`] module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sounds: Option<ZoneSounds>,
    /// Its placed effects (M6 N9): ambience the world plays while each one's place is active, as presentation alone:
    /// the [`effects`] module. At most [`effects::MAX_EFFECTS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<EffectPlacement>,
    /// Its own ambience (M6 V9): the motes that fill its air about the eye wherever no volume's nearer kinds crowd
    /// them out, by an ambience document's sidecar ID, as presentation alone: the [`ambience`](crate::ambience)
    /// module. Its atmosphere volumes may name their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambience: Option<AssetId>,
    /// Cooks its shelter tiles though its weather plan names no state that lets rain or snow fall (M6 W6): a zone a
    /// tool's, a cutscene's or a trip's weather may still rain on. A zone whose plan may let them fall cooks them
    /// without it; either way measured from the meshes it draws: the [`shelter`](crate::shelter) module.
    #[serde(default, skip_serializing_if = "is_false")]
    pub shelter: bool,
    /// Its layers (M6 T8b): `.zonelayer.ron` documents, each a path from this document's directory, holding more of
    /// its placements, instances and lights, which a cook appends to its own in this order: the [`layers`] module.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<String>,
    /// Its props (M7 D3b): crates and barrels the simulation moves, each of a kind described in a document of its own:
    /// the [`props`] module. At most [`props::MAX_PROPS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<ZoneProp>,
}

impl Versioned for ZoneDocument {
    /// 1: M3 W1. 2: M6 T8a's IDs, which a version 1 document reads with from its entries' places
    /// ([`ZoneDocument::with_place_ids`]); every other field it adds is optional, so a version 1 document decodes as it is.
    /// M6 T8b's `layers` is one of those: optional at version 2, so a zone that names none writes as it did.
    /// 3: M7 D3b's `props`, optional too, so a version 2 document decodes as it is, with none.
    const VERSION: u32 = 3;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        match version {
            1 => data.decode::<Self>().map(Self::with_place_ids).map_err(VersionError::Decode),
            2 => data.decode::<Self>().map_err(VersionError::Decode),
            found => Err(VersionError::TooOld { found, oldest: 1 }),
        }
    }
}

/// One placed prefab, transformed by `at · turn · scale`, or `at · rotation · scale`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Placement {
    /// Unique among the zone's IDs: its identity (see the [module docs](self)).
    #[serde(default)]
    pub id: String,
    /// An assembly, by its sidecar's ID.
    pub prefab: AssetId,
    #[serde(default)]
    pub at: [f32; 3],
    /// Degrees about +Y, counter-clockwise seen from above.
    #[serde(default)]
    pub turn: f32,
    /// Degrees about the zone's X, Y and Z, in place of `turn`: see [`orientation`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<[f32; 3]>,
    #[serde(default = "unit_scale")]
    pub scale: [f32; 3],
    /// Material assets in place of those the prefab's sidecar binds, by the prefab's slot names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub materials: BTreeMap<String, AssetId>,
    /// Stays for as long as the zone does, in no cell.
    #[serde(default, skip_serializing_if = "is_false")]
    pub backdrop: bool,
    /// Each of the assembly's own placements is a piece, in the cell its position falls in, rather than
    /// the whole being one piece at `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<Split>,
    /// The zone's colliders that stand for what this draws, by name: what a body meets of it, since a zone's
    /// colliders are a document of their own. A cook holds each to what this draws, so moving one without
    /// the other is refused (M4 X1). With none, nothing holds it to the colliders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colliders: Vec<String>,
}

/// How a [`Placement`] of a whole town is cut along the grid.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Split {
    /// Which of the assembly's placements go in the backdrop, by what they place (`"#ground"`,
    /// `"kenney/rock-*"`, `"@hall"`), `*` matching any run of characters.
    #[serde(default)]
    pub backdrop: Vec<String>,
}

/// One mesh asset drawn on its own, transformed by `at · turn · scale`, or `at · rotation · scale`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Instance {
    /// Unique among the zone's IDs: its identity (see the [module docs](self)).
    #[serde(default)]
    pub id: String,
    pub mesh: AssetId,
    #[serde(default)]
    pub at: [f32; 3],
    /// Degrees about +Y, counter-clockwise seen from above.
    #[serde(default)]
    pub turn: f32,
    /// Degrees about the zone's X, Y and Z, in place of `turn`: see [`orientation`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<[f32; 3]>,
    /// An even number of axes may be negative. Instances share their mesh's triangle winding.
    #[serde(default = "unit_scale")]
    pub scale: [f32; 3],
    /// Stays for as long as the zone does, in no cell.
    #[serde(default, skip_serializing_if = "is_false")]
    pub backdrop: bool,
    /// The zone's colliders that stand for what this draws, by name: what a body meets of it, since a zone's
    /// colliders are a document of their own. A cook holds each to what this draws, so moving one without
    /// the other is refused (M4 X1). With none, nothing holds it to the colliders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colliders: Vec<String>,
    /// It rides the water (M6 H5), placed at its waterline: its footprint and its tether, as presentation alone
    /// (the [`floaters`](crate::floaters) module). Its colliders stay where they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floats: Option<Floats>,
    /// It's far dressing (M6 W22b): a far rock or a landmark, which a tier that leaves far dressing out doesn't place
    /// (Mobile-Low's, by the tier table's `far_dressing`). Every cook keeps it, flagged in
    /// [`ZonePresentation::far`], so one phone cook serves both phone tiers. A backdrop instance with no collider,
    /// so a body never meets what a tier doesn't draw, and no cell's proxy merges it.
    #[serde(default, skip_serializing_if = "is_false")]
    #[reflect(default)]
    pub far: bool,
}

/// A local light, as the renderer's `LocalLight` takes one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Light {
    /// Unique among the zone's IDs: its identity (see the [module docs](self)).
    #[serde(default)]
    pub id: String,
    pub position: [f32; 3],
    /// Linear RGB.
    pub color: [f32; 3],
    pub intensity: f32,
    /// Distance in metres at which it has faded to nothing.
    pub range: f32,
    #[serde(default)]
    pub shape: LightShape,
    /// Its intensity follows time of day's night, as a lamp's does.
    #[serde(default, skip_serializing_if = "is_false")]
    pub at_night: bool,
    /// Stays for as long as the zone does, in no cell.
    #[serde(default, skip_serializing_if = "is_false")]
    pub backdrop: bool,
    /// Its intensity and lit radius gutter, as a torch's do (M6 V3), as presentation alone; left out, steady.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[reflect(default)]
    pub flicker: Option<LightFlicker>,
    /// A soft cone of its light in the air (M6 V10): the [`beams`](crate::beams) module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[reflect(default)]
    pub beam: Option<LightBeam>,
}

/// The most a [`LightFlicker`] changes a second.
pub const MAX_FLICKER_RATE: f32 = 30.0;

/// How a [`Light`] flickers (M6 V3): it dims toward `1 − amplitude` of its intensity and its lit radius (the
/// darkness it lifts, `sapphire_look::fog::FogLift`) and back, by a value noise over the presentation clock at
/// `rate` changes a second, its phase the light's ID's: the same at the same clock, frame rate or not, with no
/// state. The simulation never reads it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct LightFlicker {
    /// How far it dims at its deepest, a share of its intensity, 0 to 1.
    pub amplitude: f32,
    /// How many times a second it changes, above 0 and at most [`MAX_FLICKER_RATE`].
    pub rate: f32,
}

impl LightFlicker {
    /// Checks its values, naming the field that's wrong.
    pub(crate) fn check(&self) -> Result<(), (&'static str, String)> {
        let (amplitude, rate) = (self.amplitude, self.rate);
        if !(amplitude.is_finite() && (0.0..=1.0).contains(&amplitude)) {
            return Err(("amplitude", format!("{amplitude} isn't from 0 to 1")));
        }
        if !(rate.is_finite() && rate > 0.0 && rate <= MAX_FLICKER_RATE) {
            return Err(("rate", format!("{rate} isn't above 0 and at most {MAX_FLICKER_RATE} a second")));
        }
        Ok(())
    }
}

/// The shape of a [`Light`]'s light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub enum LightShape {
    #[default]
    Point,
    /// A cone along `direction`, which needn't be unit length; angles are half angles. `shadow` asks
    /// it to cast shadows (M5 L16): on the desktop tiers the renderer gives up to a few such lamps
    /// nearest the view a cached shadow tile each, and none past 120° across; phones cast none.
    Spot {
        direction: [f32; 3],
        inner_degrees: f32,
        outer_degrees: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        shadow: bool,
    },
}

/// A place something spawns at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Spawner {
    /// Unique among the zone's spawners: its identity (see the [module docs](self)).
    pub name: String,
    /// Where its feet stand, in metres.
    pub position: [f32; 3],
    /// About +Y, in degrees; 0 faces +Z.
    #[serde(default)]
    pub yaw_degrees: f32,
    /// What spawns here, by a name gameplay knows.
    pub spawns: String,
    /// The spline in this zone that what spawns here walks, if it walks one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patrol: Option<String>,
}

/// A way out of a zone: all there is to say of a transition but how it looks (M3 W4). A trigger whose `event`
/// is an exit's name is that exit's door, for whoever hears triggers.
///
/// Naming a zone loads nothing of it and puts nothing of it in this zone's pack: the two stay apart, however
/// they lead to each other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Exit {
    /// Unique among the zone's exits: its identity (see the [module docs](self)).
    pub name: String,
    /// The zone it leads to: a `.zone.ron` source, by its sidecar's ID.
    pub to: AssetId,
    /// Which of that zone's spawners whoever takes it arrives at. A cook holds the two together.
    pub arrive: String,
    /// Whether that zone's pack comes in ahead of time, as long as anyone's in this zone: what makes this
    /// zone a hub. It costs memory for a door that may not be taken, so an exit only asks if it's likely.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prefetch: bool,
}

/// Where a zone's navmesh bakes, and which of what it finds is real.
///
/// A bake finds every flat top a character could stand on, roofs and crates too, and most of them lead
/// nowhere. **The ground that's real is what a character can walk to from a spawner or from a seed:** a
/// cook floods out from each and drops the rest, and a spawner off the mesh fails the cook, by its field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ZoneNavigation {
    /// One corner of where a character can be, as metres on X and Z. Ground drawn past this bakes no
    /// tiles, however far it goes on.
    pub min: [f32; 2],
    /// The other corner.
    pub max: [f32; 2],
    /// Ground that's real although no spawner stands on it: somewhere a player reaches by a jump or a
    /// cutscene, say. In metres, at a character's feet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seeds: Vec<[f32; 3]>,
}

/// A volume that raises an event when something enters it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Trigger {
    /// Unique among the zone's triggers: its identity (see the [module docs](self)).
    pub name: String,
    /// The volume's center, in metres.
    pub position: [f32; 3],
    pub volume: Volume,
    /// What it raises, by a name gameplay knows.
    pub event: String,
}

/// Somewhere a walk through the zone can start again (M3 B4): what a save names to start the zone there,
/// and what a teleport puts a player back at. A player standing in its volume with no encounter running
/// has reached it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    /// Unique among the zone's checkpoints: its identity (see the [module docs](self)), which a save holds.
    pub name: String,
    /// Where a player's feet stand when the zone starts here, in metres.
    pub position: [f32; 3],
    /// About +Y, in degrees; 0 faces +Z.
    #[serde(default)]
    pub yaw_degrees: f32,
    /// What reaches it, about its position.
    pub volume: Volume,
}

/// A trigger's or a checkpoint's volume, about its position.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub enum Volume {
    /// Along the zone's axes.
    Box {
        half_extents: [f32; 3],
    },
    Sphere {
        radius: f32,
    },
}

/// Points in order: a Catmull-Rom's control points for a camera to ride, or, for a spawner naming it as its
/// `patrol`, where to walk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Spline {
    /// Unique among the zone's splines: its identity (see the [module docs](self)).
    pub name: String,
    pub points: Vec<[f32; 3]>,
    /// Whether it runs on from its last point to its first.
    #[serde(default, skip_serializing_if = "is_false")]
    pub closed: bool,
}

fn unit_scale() -> [f32; 3] {
    [1.0; 3]
}

/// What an editor's "add" starts a placement as (M6 T8a): no prefab yet, at the origin, unscaled.
impl Default for Placement {
    fn default() -> Self {
        Self {
            id: String::new(),
            prefab: AssetId::from_bytes([0; 16]),
            at: [0.0; 3],
            turn: 0.0,
            rotation: None,
            scale: unit_scale(),
            materials: BTreeMap::new(),
            backdrop: false,
            split: None,
            colliders: Vec::new(),
        }
    }
}

/// What an editor's "add" starts an instance as: no mesh yet, at the origin, unscaled.
impl Default for Instance {
    fn default() -> Self {
        Self {
            id: String::new(),
            mesh: AssetId::from_bytes([0; 16]),
            at: [0.0; 3],
            turn: 0.0,
            rotation: None,
            scale: unit_scale(),
            backdrop: false,
            colliders: Vec::new(),
            floats: None,
            far: false,
        }
    }
}

/// What an editor's "add" starts a light as: a white point at the origin that reaches a few metres.
impl Default for Light {
    fn default() -> Self {
        Self {
            id: String::new(),
            position: [0.0; 3],
            color: [1.0; 3],
            intensity: 1.0,
            range: 4.0,
            shape: LightShape::Point,
            at_night: false,
            backdrop: false,
            flicker: None,
            beam: None,
        }
    }
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

/// A zone document that can't cook, or a cooked zone the runtime refuses.
#[derive(Debug, thiserror::Error)]
pub enum ZoneError {
    #[error(transparent)]
    Document(#[from] Box<DocumentError>),
    #[error(transparent)]
    Cooked(#[from] CookedError),
    #[error("`{field}`: {problem}")]
    Invalid { field: String, problem: String },
    /// A digest needs an asset the zone names, which whoever asked for it didn't hand over.
    #[error("the zone's {what} {id} isn't loaded")]
    NotLoaded { what: &'static str, id: AssetId },
}

impl ZoneError {
    pub(crate) fn invalid(field: impl Into<String>, problem: impl Into<String>) -> Self {
        Self::Invalid { field: field.into(), problem: problem.into() }
    }
}

/// What a cook made of a zone's geometry and read from its meshes, for [`ZoneDocument::cook`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoneGeometry {
    /// Each place's merged mesh, if it has one, and its bounds in the zone's space.
    pub meshes: BTreeMap<Place, (AssetId, Bounds)>,
    /// Each of the document's instances' bounds as placed, in its order.
    pub instances: Vec<Bounds>,
    /// The text of the document's `day`.
    pub day: Option<String>,
    /// The text of the document's `rigs`.
    pub rigs: Option<String>,
    /// The text of its weather plan's `states`.
    pub weather: Option<String>,
    /// The navmesh baked for the document's `navigation`.
    pub navigation: Option<AssetId>,
    /// The pack each of the document's exits leads into, in its order.
    pub exit_packs: Vec<String>,
    /// The reflection probes baked for the document's `reflections`, if it has any.
    pub reflections: Option<AssetId>,
    /// The scatter sets planned for the document's `foliage`, if it names one.
    pub foliage: Option<CookedZoneFoliage>,
    /// Its far trees (M6 W16c), a sub-asset of the zone, if its foliage has a kind with an impostor atlas.
    pub far_trees: Option<AssetId>,
    /// The text of each look its atmosphere volumes name, in [`ZoneDocument::volume_looks`]' order.
    pub volume_looks: Vec<String>,
    /// Each ambience it and its volumes name, in [`ZoneDocument::named_ambience`]' order (M6 V9).
    pub ambience: Vec<crate::Ambience>,
    /// The zone's own collider set, its `colliders` with its foliage's trunks joined (M6 G1b), if it has one:
    /// what its simulation reads in place of `colliders`.
    pub joined_colliders: Option<AssetId>,
    /// Each lake's and river's drawn surface (`.swater`, M6 W3a), and the sea's coast's info texture (M6 H2),
    /// by the body's name: a body the cook drew none for has none.
    pub water: BTreeMap<String, AssetId>,
    /// Each river's stretches, falls and effect sites (M6 H3a, [`crate::water::river`]), by the body's name: a
    /// river the cook read none for has none.
    pub rivers: BTreeMap<String, CookedRiver>,
    /// The document's `terrain` as the cook made it (M6 W12a): its field for the simulation and its tiles at the
    /// cook's spacing for the presentation.
    pub terrain: Option<(CookedTerrainField, CookedZoneTerrain)>,
    /// The names of its terrain's layer table's layers, in the table's order (M6 W13b): what its `surfaces`'
    /// `layers` rows name a layer by. Empty for a zone with no terrain.
    pub terrain_layers: Vec<String>,
    /// Each cell's proxy (M6 J7b, [`ZonePresentation::proxies`]), for a zone whose sidecar asks for them: a cell
    /// with none has none.
    pub proxies: BTreeMap<Place, AssetId>,
    /// A shelter tile for each cell, at the cook's texel (M6 W6), if its weather may let rain or snow fall.
    pub shelter: Option<crate::shelter::CookedZoneShelter>,
    /// Each kind its props name, in [`ZoneDocument::prop_kinds`]' order (M7 D3b).
    pub prop_kinds: Vec<PropKind>,
}

impl ZoneDocument {
    /// Reads a document from RON text and checks it.
    pub fn from_ron(text: &str) -> Result<Self, ZoneError> {
        let document: Self = sapphire_serialize::from_ron(text).map_err(Box::new)?;
        document.check()?;
        Ok(document)
    }

    /// Whether a placement cuts its prefab along the grid. Such a zone's placements cook into its cells
    /// alone, with no mesh of their shapes ([`Placement::shape_name`]), since a whole town's prefab would
    /// be the town again.
    #[must_use]
    pub fn has_split(&self) -> bool {
        self.placements.iter().any(|placement| placement.split.is_some())
    }

    /// Where a thing placed at `at` belongs.
    #[must_use]
    pub fn place_of(&self, at: [f32; 3], backdrop: bool) -> Place {
        if backdrop { Place::Backdrop } else { Place::Cell(self.grid.cell_of(at)) }
    }

    /// Every look its atmosphere volumes name, by path, each once in the order first named: the files a cook
    /// reads for [`ZoneGeometry::volume_looks`].
    #[must_use]
    pub fn volume_looks(&self) -> Vec<&str> {
        atmosphere::looks(&self.volumes)
    }

    /// Every kind its props name, by path, each once in the order first named: the files a cook reads for
    /// [`ZoneGeometry::prop_kinds`].
    #[must_use]
    pub fn prop_kinds(&self) -> Vec<&str> {
        props::kinds(&self.props).into_iter().map(|(_, kind)| kind).collect()
    }

    /// Every ambience it names, its own first and then its volumes' in their order, each once, with the field that
    /// first names it (M6 V9): the documents a cook reads for [`ZoneGeometry::ambience`].
    #[must_use]
    pub fn named_ambience(&self) -> Vec<(String, AssetId)> {
        crate::ambience::named(self.ambience, &self.volumes)
    }

    /// What the cook warns of without refusing it: a fixed `weather` beside a `weather_plan`, whose
    /// accumulated shares lie over it (M6 Y2, m6-plan §3), so its wetness and puddles never draw.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if self.weather.is_some() && self.weather_plan.is_some() {
            warnings.push(
                "weather: its wetness and puddles are shadowed by the weather_plan's accumulated shares, \
                 which lie over them; drop one"
                    .to_owned(),
            );
        }
        warnings
    }

    /// Checks everything that needs nothing outside the document, naming the field.
    pub fn check(&self) -> Result<(), ZoneError> {
        self.grid.check().map_err(|problem| ZoneError::invalid("grid.cell_size", problem))?;
        for (list, count) in [
            ("placements", self.placements.len()),
            ("instances", self.instances.len()),
            ("lights", self.lights.len()),
            ("spawners", self.spawners.len()),
            ("triggers", self.triggers.len()),
            ("checkpoints", self.checkpoints.len()),
            ("splines", self.splines.len()),
            ("navigation.seeds", self.navigation.as_ref().map_or(0, |navigation| navigation.seeds.len())),
            ("encounters", self.encounters.len()),
            ("exits", self.exits.len()),
        ] {
            if count > MAX_ENTRIES {
                return Err(ZoneError::invalid(
                    list,
                    format!("{count} is more than the {MAX_ENTRIES} it may hold"),
                ));
            }
        }
        ids::check(self)?;
        check_dressing(&self.placements, &self.instances, &self.lights, self.colliders.is_some())?;
        if self.shelter {
            crate::shelter::check_grid(self.grid)
                .map_err(|problem| ZoneError::invalid("grid.cell_size", problem))?;
        }
        if let Some((index, _)) = self
            .instances
            .iter()
            .enumerate()
            .filter(|(_, instance)| instance.floats.is_some())
            .nth(MAX_FLOATERS)
        {
            return Err(ZoneError::invalid(
                format!("instances[{index}].floats"),
                format!("a zone holds at most {MAX_FLOATERS} floaters"),
            ));
        }
        if let Some((index, _)) =
            self.lights.iter().enumerate().filter(|(_, light)| light.beam.is_some()).nth(MAX_BEAMS)
        {
            return Err(ZoneError::invalid(
                format!("lights[{index}].beam"),
                format!("a zone holds at most {MAX_BEAMS} beams"),
            ));
        }
        layers::check_paths(&self.layers)?;
        let invalid = |field: String| move |problem: String| ZoneError::invalid(field, problem);
        if let Some(day) = &self.day {
            check_path(day).map_err(invalid("day".to_owned()))?;
        }
        if let Some(rigs) = &self.rigs {
            check_path(rigs).map_err(invalid("rigs".to_owned()))?;
        }
        if self.reflections.len() > reflections::MAX_PROBES {
            let problem = format!(
                "{} probes is more than the {} a zone may hold: the renderer keeps a zone's probes in one array \
                 of the device floor's 256 layers, six to a probe, so place fewer",
                self.reflections.len(),
                reflections::MAX_PROBES,
            );
            return Err(ZoneError::invalid("reflections", problem));
        }
        check_names("reflections", self.reflections.iter().map(|probe| probe.name.as_str()))?;
        for (index, probe) in self.reflections.iter().enumerate() {
            probe.check().map_err(|(field, problem)| {
                ZoneError::invalid(format!("reflections[{index}].{field}"), problem)
            })?;
        }
        if let Some(wind) = &self.wind {
            wind.check().map_err(invalid("wind".to_owned()))?;
        }
        if let Some(weather) = &self.weather {
            weather.check().map_err(invalid("weather".to_owned()))?;
        }
        if let Some(fog) = &self.fog {
            fog.check().map_err(invalid("fog".to_owned()))?;
        }
        if let Some(froxels) = &self.froxels {
            froxels.check().map_err(invalid("froxels".to_owned()))?;
        }
        if let Some(plan) = &self.weather_plan {
            weather::check(plan)?;
        }
        check_names("spawners", self.spawners.iter().map(|spawner| spawner.name.as_str()))?;
        for (index, spawner) in self.spawners.iter().enumerate() {
            let field = |name: &str| format!("spawners[{index}].{name}");
            check_position(spawner.position).map_err(invalid(field("position")))?;
            check_finite(spawner.yaw_degrees).map_err(invalid(field("yaw_degrees")))?;
            check_name(&spawner.spawns).map_err(invalid(field("spawns")))?;
            if let Some(patrol) = &spawner.patrol {
                self.check_patrol(patrol).map_err(invalid(field("patrol")))?;
            }
        }
        check_names("triggers", self.triggers.iter().map(|trigger| trigger.name.as_str()))?;
        for (index, trigger) in self.triggers.iter().enumerate() {
            let field = |name: &str| format!("triggers[{index}].{name}");
            check_position(trigger.position).map_err(invalid(field("position")))?;
            trigger.volume.cooked().check().map_err(invalid(field("volume")))?;
            check_name(&trigger.event).map_err(invalid(field("event")))?;
        }
        check_names("checkpoints", self.checkpoints.iter().map(|checkpoint| checkpoint.name.as_str()))?;
        for (index, checkpoint) in self.checkpoints.iter().enumerate() {
            let field = |name: &str| format!("checkpoints[{index}].{name}");
            check_position(checkpoint.position).map_err(invalid(field("position")))?;
            check_finite(checkpoint.yaw_degrees).map_err(invalid(field("yaw_degrees")))?;
            checkpoint.volume.cooked().check().map_err(invalid(field("volume")))?;
        }
        check_names("splines", self.splines.iter().map(|spline| spline.name.as_str()))?;
        for (index, spline) in self.splines.iter().enumerate() {
            let field = format!("splines[{index}].points");
            check_points(spline.points.len(), |point| spline.points[point]).map_err(invalid(field))?;
        }
        if self.terrain.is_some() {
            crate::terrain::tile_side(self.grid).map_err(invalid("grid.cell_size".to_owned()))?;
        }
        if let Some(navigation) = &self.navigation {
            self.check_navigation(navigation)?;
        }
        check_names("exits", self.exits.iter().map(|exit| exit.name.as_str()))?;
        for (index, exit) in self.exits.iter().enumerate() {
            check_name(&exit.arrive).map_err(invalid(format!("exits[{index}].arrive")))?;
        }
        if let Some(ambient) = &self.ambient {
            ambient.check()?;
        }
        rooms::check(&self.rooms)?;
        atmosphere::check(&self.volumes)?;
        crate::ambience::check(self.ambience, &self.volumes)?;
        wind_volumes::check(&self.wind_volumes)?;
        fog_volumes::check(&self.fog_volumes)?;
        if let Some(table) = &self.surfaces {
            surfaces::check(table, self.colliders.is_some(), self.terrain.is_some())?;
        }
        anchors::check(&self.anchors)?;
        props::check(&self.props)?;
        if let Some(sounds) = &self.sounds {
            sounds::check(sounds)?;
        }
        effects::check(&self.effects)?;
        if self.foliage.is_some() && self.colliders.is_none() {
            let problem = "plants stand on the zone's colliders, and it names no `colliders`";
            return Err(ZoneError::invalid("foliage", problem));
        }
        self.check_water()
    }

    /// Whether its water is some a cook can take: at most [`MAX_BODIES`] bodies and one sea, each good, each
    /// probe one of its reflections.
    fn check_water(&self) -> Result<(), ZoneError> {
        if self.water.len() > MAX_BODIES {
            let problem =
                format!("{} bodies is more than the {MAX_BODIES} a zone may hold", self.water.len());
            return Err(ZoneError::invalid("water", problem));
        }
        check_names("water", self.water.iter().map(|body| body.name.as_str()))?;
        let mut seas = 0;
        for (index, body) in self.water.iter().enumerate() {
            body.check()
                .map_err(|(field, problem)| ZoneError::invalid(format!("water[{index}].{field}"), problem))?;
            if let Some(probe) = &body.probe
                && !self.reflections.iter().any(|reflection| reflection.name == *probe)
            {
                let problem = format!("`{probe}` isn't one of the zone's reflections");
                return Err(ZoneError::invalid(format!("water[{index}].probe"), problem));
            }
            // The probe the cook places for a body that names none (M6 W3a) joins the zone's.
            if let Some(placed) = body.placed_probe() {
                let field = format!("water[{index}].probe");
                if self.reflections.iter().any(|reflection| reflection.name == placed.name) {
                    let problem = format!(
                        "it names no probe, and the one the cook would place for it takes its name, `{}`, which one \
                         of the zone's reflections has: name that one here, or rename it",
                        placed.name
                    );
                    return Err(ZoneError::invalid(field, problem));
                }
                placed.check().map_err(|(_, problem)| {
                    ZoneError::invalid(field, format!("the probe the cook would place for it: {problem}. Name an explicit reflection probe"))
                })?;
            }
            if body.shape.kind() == WaterKind::Ocean {
                seas += 1;
                if seas > 1 {
                    let problem = "a zone has one sea at most: it lies everywhere the ground is under it";
                    return Err(ZoneError::invalid(format!("water[{index}].shape"), problem));
                }
            }
        }
        let probes = self.reflection_probes().len();
        if probes > reflections::MAX_PROBES {
            let problem = format!(
                "the zone's reflections and the probes the cook places for its water come to {probes}, more than \
                 the {} a zone may hold: name one of its reflections for some of its bodies",
                reflections::MAX_PROBES
            );
            return Err(ZoneError::invalid("water", problem));
        }
        Ok(())
    }

    /// The reflection probes a cook bakes: the document's `reflections`, then the probe it places for each water
    /// body that names none, in the document's order ([`WaterBody::placed_probe`], M6 W3a). A zone whose bodies
    /// each name one, or that has no water, bakes its `reflections` alone.
    #[must_use]
    pub fn reflection_probes(&self) -> Vec<ReflectionProbe> {
        let placed = self.water.iter().filter_map(WaterBody::placed_probe);
        self.reflections.iter().cloned().chain(placed).collect()
    }

    /// Its ambient characters, cooked, if it has any: an asset of its own, never part of [`Zone`], so a
    /// zone without them cooks as it did before they existed (the [`ambient`](crate::ambient) module).
    pub fn cook_ambient(&self) -> Result<Option<Ambient>, ZoneError> {
        self.ambient.as_ref().map(ZoneAmbient::cook).transpose()
    }

    /// Whether a spawner may name `patrol` as what it walks.
    fn check_patrol(&self, patrol: &str) -> Result<(), String> {
        if self.navigation.is_none() {
            return Err("a patrol walks the zone's navmesh, and it asks for none".to_owned());
        }
        if !self.splines.iter().any(|spline| spline.name == patrol) {
            return Err(format!("`{patrol}` isn't one of the zone's splines"));
        }
        Ok(())
    }

    /// The splines some spawner walks, with where each is in `splines`, in that order.
    pub fn patrols(&self) -> impl Iterator<Item = (usize, &Spline)> {
        self.splines.iter().enumerate().filter(|(_, spline)| {
            self.spawners.iter().any(|spawner| spawner.patrol.as_deref() == Some(spline.name.as_str()))
        })
    }

    fn check_navigation(&self, navigation: &ZoneNavigation) -> Result<(), ZoneError> {
        let field = |name: &str| format!("navigation.{name}");
        let invalid = |field: String| move |problem: String| ZoneError::invalid(field, problem);
        let ZoneNavigation { min, max, seeds } = navigation;
        check_position([min[0], 0.0, min[1]]).map_err(invalid(field("min")))?;
        check_position([max[0], 0.0, max[1]]).map_err(invalid(field("max")))?;
        if min[0] >= max[0] || min[1] >= max[1] {
            let problem = format!("{min:?} isn't below {max:?} on both axes");
            return Err(ZoneError::invalid(field("min"), problem));
        }
        for (index, seed) in seeds.iter().enumerate() {
            check_position(*seed).map_err(invalid(format!("navigation.seeds[{index}]")))?;
        }
        // Terrain alone is ground enough to bake over (M6 W12c).
        if self.colliders.is_none() && self.terrain.is_none() {
            return Err(ZoneError::invalid(
                "navigation",
                "a navmesh bakes from the zone's `colliders` and its `terrain`, and it names neither",
            ));
        }
        if self.spawners.is_empty() && seeds.is_empty() {
            return Err(ZoneError::invalid(
                "navigation",
                "nothing says which ground is real: it needs a spawner, or an entry in `seeds`",
            ));
        }
        Ok(())
    }

    /// What the simulation reads of this document, with stable IDs, in ID order. A document that names a
    /// `terrain` is refused by that field: its field of heights is the cook's to make from the tiles, as the
    /// navigation is, so only a cooked zone holds it (M6 W12a). So is one with props, whose kinds are documents of
    /// their own: [`Self::simulation_with`] takes them.
    pub fn simulation(&self) -> Result<ZoneSimulation, ZoneError> {
        self.simulation_with(&[]).map(|(simulation, _)| simulation)
    }

    /// [`Self::simulation`] of a zone with props, from each of [`Self::prop_kinds`] as read, in its order, with what
    /// presentation reads of each prop: the pairing a cooked zone holds them to.
    pub fn simulation_with(
        &self,
        kinds: &[PropKind],
    ) -> Result<(ZoneSimulation, Vec<CookedPropLook>), ZoneError> {
        if self.terrain.is_some() {
            return Err(ZoneError::invalid(
                "terrain",
                "its field of heights is the cook's to make from its tiles: read the cooked zone",
            ));
        }
        self.simulation_but_terrain(kinds)
    }

    /// [`Self::simulation_with`] with no terrain, which a cook fills.
    fn simulation_but_terrain(
        &self,
        kinds: &[PropKind],
    ) -> Result<(ZoneSimulation, Vec<CookedPropLook>), ZoneError> {
        self.check()?;
        let mut spawners: Vec<CookedSpawner> = self
            .spawners
            .iter()
            .map(|spawner| CookedSpawner {
                id: Name::new(&spawner.name).as_u64(),
                name: spawner.name.clone(),
                position: spawner.position,
                yaw_degrees: spawner.yaw_degrees,
                spawns: spawner.spawns.clone(),
                patrol: spawner.patrol.as_deref().map(|patrol| Name::new(patrol).as_u64()),
            })
            .collect();
        spawners.sort_unstable_by_key(|spawner| spawner.id);
        let mut patrols: Vec<CookedPatrol> = self
            .patrols()
            .map(|(_, spline)| CookedPatrol {
                id: Name::new(&spline.name).as_u64(),
                name: spline.name.clone(),
                points: spline.points.clone(),
                closed: spline.closed,
            })
            .collect();
        patrols.sort_unstable_by_key(|patrol| patrol.id);
        let mut triggers: Vec<CookedTrigger> = self
            .triggers
            .iter()
            .map(|trigger| CookedTrigger {
                id: Name::new(&trigger.name).as_u64(),
                name: trigger.name.clone(),
                position: trigger.position,
                volume: trigger.volume.cooked(),
                event: trigger.event.clone(),
            })
            .collect();
        triggers.sort_unstable_by_key(|trigger| trigger.id);
        let mut checkpoints: Vec<CookedCheckpoint> = self
            .checkpoints
            .iter()
            .map(|checkpoint| CookedCheckpoint {
                id: Name::new(&checkpoint.name).as_u64(),
                name: checkpoint.name.clone(),
                position: checkpoint.position,
                yaw_degrees: checkpoint.yaw_degrees,
                volume: checkpoint.volume.cooked(),
            })
            .collect();
        checkpoints.sort_unstable_by_key(|checkpoint| checkpoint.id);
        check_distinct("spawners", &spawners, |spawner| (spawner.id, &spawner.name))?;
        check_distinct("triggers", &triggers, |trigger| (trigger.id, &trigger.name))?;
        check_distinct("checkpoints", &checkpoints, |checkpoint| (checkpoint.id, &checkpoint.name))?;
        let mut exits: Vec<CookedExit> = self
            .exits
            .iter()
            .map(|exit| CookedExit {
                id: Name::new(&exit.name).as_u64(),
                name: exit.name.clone(),
                to: exit.to,
                pack: String::new(),
                arrive: Name::new(&exit.arrive).as_u64(),
                prefetch: exit.prefetch,
            })
            .collect();
        exits.sort_unstable_by_key(|exit| exit.id);
        check_distinct("exits", &exits, |exit| (exit.id, &exit.name))?;
        check_distinct("patrols", &patrols, |patrol| (patrol.id, &patrol.name))?;
        let mut water: Vec<CookedWaterVolume> = self
            .water
            .iter()
            .map(|body| {
                let (bounds_min, bounds_max) = body.shape.bounds();
                CookedWaterVolume {
                    id: Name::new(&body.name).as_u64(),
                    name: body.name.clone(),
                    shape: body.shape.clone(),
                    surface: body.surface,
                    swim: body.swim,
                    bounds_min,
                    bounds_max,
                }
            })
            .collect();
        water.sort_unstable_by_key(|body| body.id);
        check_distinct("water", &water, |body| (body.id, &body.name))?;
        let sorted_set = |ids: &[AssetId]| ids.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
        let (props, looks) = props::cook(&self.props, kinds)?;
        let simulation = ZoneSimulation {
            colliders: self.colliders,
            spawners,
            patrols,
            triggers,
            checkpoints,
            navigation: None,
            encounters: sorted_set(&self.encounters),
            exits,
            water,
            terrain: None,
            anchors: anchors::cook(&self.anchors)?,
            props,
        };
        Ok((simulation, looks))
    }

    /// The cooked zone, from what a cook made of its geometry.
    pub fn cook(&self, geometry: ZoneGeometry) -> Result<Zone, ZoneError> {
        let (mut simulation, props) = self.simulation_but_terrain(&geometry.prop_kinds)?;
        if geometry.navigation.is_some() != self.navigation.is_some() {
            let problem = format!(
                "the document asks for {} and the cook made {}",
                if self.navigation.is_some() { "a navmesh" } else { "none" },
                if geometry.navigation.is_some() { "one" } else { "none" },
            );
            return Err(ZoneError::invalid("navigation", problem));
        }
        simulation.navigation = geometry.navigation;
        let probes = self.reflection_probes().len();
        if geometry.reflections.is_some() == (probes == 0) {
            let problem = format!(
                "the document places {probes} probes and the cook baked {}",
                if geometry.reflections.is_some() { "an asset of them" } else { "none" },
            );
            return Err(ZoneError::invalid("reflections", problem));
        }
        for name in geometry.water.keys() {
            if !self.water.iter().any(|body| body.name == *name) {
                let problem = format!("the cook drew `{name}`, which is no water body of the document's");
                return Err(ZoneError::invalid("water", problem));
            }
        }
        for name in geometry.rivers.keys() {
            if !self.water.iter().any(|body| body.name == *name && body.shape.kind() == WaterKind::River) {
                return Err(ZoneError::invalid(
                    "water",
                    format!("the cook supplied river data for `{name}`, which isn't a river"),
                ));
            }
        }
        if geometry.proxies.contains_key(&Place::Backdrop) {
            return Err(ZoneError::invalid("proxies", "the backdrop cannot have a cell proxy"));
        }
        if geometry.foliage.as_ref().map(|foliage| foliage.foliage) != self.foliage {
            let problem = "the cook's scatter sets aren't of the document's foliage";
            return Err(ZoneError::invalid("foliage", problem));
        }
        // Its trunks join its colliders in a set of its own (M6 G1b), which needs a foliage document and colliders.
        if geometry.joined_colliders.is_some() && (self.foliage.is_none() || self.colliders.is_none()) {
            let problem =
                "the cook joined trunks to colliders, and the document names no foliage or no colliders";
            return Err(ZoneError::invalid("colliders", problem));
        }
        simulation.colliders = geometry.joined_colliders.or(self.colliders);
        if geometry.terrain.is_some() != self.terrain.is_some() {
            let problem = if self.terrain.is_some() {
                "the cook made none of it"
            } else {
                "the cook made terrain for none"
            };
            return Err(ZoneError::invalid("terrain", problem));
        }
        let (field, terrain) = geometry.terrain.unzip();
        let terrain_layers = geometry.terrain_layers;
        simulation.terrain = field;
        if geometry.exit_packs.len() != self.exits.len() {
            let problem = format!("{} packs for {} exits", geometry.exit_packs.len(), self.exits.len());
            return Err(ZoneError::invalid("exits", problem));
        }
        for (exit, pack) in self.exits.iter().zip(geometry.exit_packs) {
            let id = Name::new(&exit.name).as_u64();
            check_name(&pack)
                .map_err(|problem| ZoneError::invalid(format!("exit `{}`.pack", exit.name), problem))?;
            let cooked = simulation.exits.iter_mut().find(|cooked| cooked.id == id);
            cooked.expect("cooked from these exits").pack = pack;
        }
        if geometry.instances.len() != self.instances.len() {
            return Err(ZoneError::invalid(
                "instances",
                format!("{} bounds for {} instances", geometry.instances.len(), self.instances.len()),
            ));
        }

        // Each place's instances and lights, in the document's order.
        let mut instances: BTreeMap<Place, Vec<usize>> = BTreeMap::new();
        for (index, instance) in self.instances.iter().enumerate() {
            let place = self.place_of(instance.at, instance.backdrop);
            instances.entry(place).or_default().push(index);
        }
        let mut lights: BTreeMap<Place, Vec<usize>> = BTreeMap::new();
        for (index, light) in self.lights.iter().enumerate() {
            let place = self.place_of(light.position, light.backdrop);
            lights.entry(place).or_default().push(index);
        }
        let mut effects: BTreeMap<Place, Vec<usize>> = BTreeMap::new();
        for (index, placed) in self.effects.iter().enumerate() {
            let place = self.place_of(placed.position, placed.backdrop);
            effects.entry(place).or_default().push(index);
        }
        // Each river's sites (M6 H3b), in the document's order: each plays its kind's effect, looped, in its cell as
        // a placed effect does, so the world's effects fire it while its cell is resident, under their caps.
        let mut sites: BTreeMap<Place, Vec<(String, &WaterSite)>> = BTreeMap::new();
        let mut site_count = 0;
        for (index, body) in self.water.iter().enumerate() {
            let Some(river) = geometry.rivers.get(&body.name) else { continue };
            for (site_index, site) in river.sites.iter().enumerate() {
                let field = format!("water[{index}].river.sites[{site_index}]");
                sites.entry(self.place_of(site.position, false)).or_default().push((field, site));
                site_count += 1;
            }
        }
        if self.effects.len() + site_count > effects::MAX_EFFECTS {
            let problem = format!(
                "{} placed effects and {site_count} river sites are more than the {} effects a zone may place",
                self.effects.len(),
                effects::MAX_EFFECTS
            );
            return Err(ZoneError::invalid("water", problem));
        }
        let places: BTreeSet<Place> = (geometry.meshes.keys().chain(instances.keys()))
            .chain(lights.keys())
            .chain(effects.keys())
            .chain(sites.keys())
            .copied()
            .collect();
        let weather_plan = match (&self.weather_plan, geometry.weather) {
            (Some(plan), Some(text)) => Some(weather::cook(plan, text)?),
            (None, None) => None,
            (plan, _) => {
                let problem = match plan {
                    Some(_) => "the cook read no text for its states",
                    None => "the cook read states for a zone with no plan",
                };
                return Err(ZoneError::invalid("weather_plan", problem));
            }
        };

        let atmosphere = atmosphere::cook(&self.volumes, geometry.volume_looks)?;
        let ambience = crate::ambience::cook(self.ambience, &self.volumes, geometry.ambience, &atmosphere)?;
        let mut presentation = ZonePresentation {
            cell_size: self.grid.cell_size,
            backdrop: None,
            cells: Vec::with_capacity(places.len()),
            instances: Vec::with_capacity(self.instances.len()),
            lights: Vec::with_capacity(self.lights.len()),
            probes: self.probes,
            reflections: geometry.reflections,
            day: geometry.day,
            rigs: geometry.rigs,
            splines: self.cooked_splines()?,
            sky: self.sky,
            wind: self.wind,
            weather: self.weather,
            fog: self.fog,
            froxels: self.froxels,
            water: (self.cooked_water_surfaces(&simulation).into_iter())
                .zip(&simulation.water)
                .map(|(surface, volume)| CookedWaterSurface {
                    mesh: geometry.water.get(&volume.name).copied(),
                    river: geometry.rivers.get(&volume.name).cloned(),
                    ..surface
                })
                .collect(),
            rooms: rooms::cook(&self.rooms)?,
            weather_plan,
            foliage: geometry.foliage,
            far_trees: geometry.far_trees,
            atmosphere,
            terrain,
            wind_volumes: wind_volumes::cook(&self.wind_volumes)?,
            surfaces: (self.surfaces.as_ref())
                .map(|table| {
                    surfaces::cook(table, self.colliders.is_some(), self.terrain.is_some(), &terrain_layers)
                })
                .transpose()?,
            sounds: sounds::cook(self.sounds.as_ref())?,
            effects: Vec::with_capacity(self.effects.len() + site_count),
            proxies: Vec::new(),
            shelter: geometry.shelter,
            fog_volumes: fog_volumes::cook(&self.fog_volumes)?,
            beams: Vec::new(),
            ambience,
            floaters: Vec::new(),
            far: Vec::new(),
            props,
        };
        // In `Place`'s order: the backdrop's entries, then each cell's.
        for &place in &places {
            let mesh = geometry.meshes.get(&place).copied();
            let mut bounds: Option<Bounds> = None;
            let mut grow = |more: Bounds, field: String| {
                if !more.is_valid() {
                    return Err(ZoneError::invalid(
                        field,
                        format!("reaches {more:?}, past {MAX_COORDINATE} m"),
                    ));
                }
                if let Place::Cell(cell) = place
                    && let Some(reach) = self.grid.overreach(cell, more)
                {
                    return Err(ZoneError::invalid(
                        field,
                        format!(
                            "reaches {reach} m past its cell ({}, {}), more than a cell's {} m: put it in the backdrop",
                            cell.x, cell.z, self.grid.cell_size
                        ),
                    ));
                }
                bounds = Some(bounds.map_or(more, |bounds| bounds.union(more)));
                Ok(())
            };
            if let Some((_, around)) = mesh {
                grow(around, "placements".to_owned())?;
            }
            let first_instance = presentation.instances.len() as u32;
            for &index in instances.get(&place).map_or(&[][..], Vec::as_slice) {
                let instance = &self.instances[index];
                let bounds = geometry.instances[index];
                // A floater's place holds it wherever the waves and the current take it (M6 H5).
                grow(
                    instance.floats.map_or(bounds, |floats| floats.reach(bounds, instance.at)),
                    format!("instances[{index}]"),
                )?;
                if let Some(floats) = instance.floats {
                    let at = presentation.instances.len() as u32;
                    let Floats { size, tether } = floats;
                    presentation.floaters.push(CookedFloater { instance: at, size, tether });
                }
                if instance.far {
                    presentation.far.push(presentation.instances.len() as u32);
                }
                presentation.instances.push(instance.cooked());
            }
            let first_light = presentation.lights.len() as u32;
            for &index in lights.get(&place).map_or(&[][..], Vec::as_slice) {
                let light = &self.lights[index];
                grow(light.bounds(), format!("lights[{index}]"))?;
                if let Some(beam) = &light.beam {
                    presentation.beams.push(beam.cooked(presentation.lights.len() as u32));
                }
                presentation.lights.push(light.cooked());
            }
            // An effect's place is its point: its cell is active as the focus nears it, whatever it puts out.
            let cell = match place {
                Place::Backdrop => None,
                Place::Cell(_) => Some(presentation.cells.len() as u32),
            };
            for &index in effects.get(&place).map_or(&[][..], Vec::as_slice) {
                let placed = &self.effects[index];
                grow(Bounds { min: placed.position, max: placed.position }, format!("effects[{index}]"))?;
                presentation.effects.push(placed.cooked(cell));
            }
            for (field, site) in sites.get(&place).map_or(&[][..], Vec::as_slice) {
                grow(Bounds { min: site.position, max: site.position }, field.clone())?;
                presentation.effects.push(site.cooked(cell));
            }
            let bounds = bounds.expect("a place has a mesh, an instance, a light or an effect");
            let contents = PlaceContents {
                mesh: mesh.map(|(id, _)| id),
                bounds_min: bounds.min,
                bounds_max: bounds.max,
                first_instance,
                instance_count: presentation.instances.len() as u32 - first_instance,
                first_light,
                light_count: presentation.lights.len() as u32 - first_light,
            };
            match place {
                Place::Backdrop => presentation.backdrop = Some(contents),
                Place::Cell(cell) => {
                    presentation.cells.push(ZoneCell { coord: [cell.x, cell.z], contents });
                    presentation.proxies.push(geometry.proxies.get(&place).copied());
                }
            }
        }
        // A proxy stands in for a cell that has something to draw, and a zone with none lists none.
        if let Some(place) = geometry.proxies.keys().find(|place| !places.contains(place)) {
            return Err(ZoneError::invalid(
                "proxies",
                format!("the cook made one for {place:?}, which has nothing"),
            ));
        }
        if geometry.proxies.is_empty() {
            presentation.proxies.clear();
        }
        Ok(Zone { simulation, presentation })
    }

    /// What drawing reads of each body, in the simulation's order: the pairing a cooked zone holds its surfaces
    /// to (`Zone::validate`), which a simulation's archive with no presentation keeps too (M6 W1).
    ///
    /// # Panics
    ///
    /// If `simulation` isn't this document's, or names a probe [`Self::check`] wouldn't pass.
    ///
    /// Each reflects its probe by its place among [`Self::reflection_probes`], the one the cook places for it if
    /// it names none, and has no mesh: [`Self::cook`] gives each lake and river the one its cook drew.
    #[must_use]
    pub fn cooked_water_surfaces(&self, simulation: &ZoneSimulation) -> Vec<CookedWaterSurface> {
        let probes = self.reflection_probes();
        simulation
            .water
            .iter()
            .map(|volume| {
                let body =
                    self.water.iter().find(|body| body.name == volume.name).expect("cooked from these");
                let name = body.probe.as_ref().unwrap_or(&body.name);
                let probe = (body.shape.kind() != WaterKind::Ocean || body.probe.is_some()).then(|| {
                    let index = probes.iter().position(|reflection| reflection.name == *name);
                    index.expect("`check` found it, or it's the one the cook places") as u32
                });
                CookedWaterSurface {
                    id: volume.id,
                    material: body.material,
                    probe,
                    shore_margin: body.shore_margin,
                    mesh: None,
                    river: None,
                }
            })
            .collect()
    }

    fn cooked_splines(&self) -> Result<Vec<CookedSpline>, ZoneError> {
        let mut splines: Vec<CookedSpline> = self
            .splines
            .iter()
            .map(|spline| CookedSpline {
                id: Name::new(&spline.name).as_u64(),
                name: spline.name.clone(),
                points: spline.points.clone(),
                closed: spline.closed,
            })
            .collect();
        splines.sort_unstable_by_key(|spline| spline.id);
        check_distinct("splines", &splines, |spline| (spline.id, &spline.name))?;
        Ok(splines)
    }
}

impl Volume {
    pub(crate) fn cooked(self) -> CookedVolume {
        match self {
            Self::Box { half_extents } => CookedVolume::Box { half_extents },
            Self::Sphere { radius } => CookedVolume::Sphere { radius },
        }
    }
}

impl Placement {
    /// What a cook calls the mesh of this placement's prefab on its own, which an editor draws it with
    /// (M3 E5): `prefab/<hash>`, by its prefab, the materials it swaps and the axes its scale mirrors, so
    /// placements alike in those share one, wherever they stand, however turned and however large. The
    /// mesh is the prefab mirrored as [`Self::mirror`] says, and drawn at [`Self::shape_transform`].
    #[must_use]
    pub fn shape_name(&self) -> String {
        let mut hasher = xxhash_rust::xxh3::Xxh3::new();
        hasher.update(&self.prefab.to_bytes());
        for (slot, material) in &self.materials {
            hasher.update(&(slot.len() as u64).to_le_bytes());
            hasher.update(slot.as_bytes());
            hasher.update(&material.to_bytes());
        }
        hasher.update(&self.mirror().map(|sign| u8::from(sign < 0.0)));
        format!("prefab/{:016x}", hasher.digest())
    }

    /// The sign of its scale on each axis: what of its transform a mesh of its shape holds, since a mirror turns
    /// triangles inside out and a renderer draws only one side.
    #[must_use]
    pub fn mirror(&self) -> [f32; 3] {
        self.scale.map(|scale| if scale < 0.0 { -1.0 } else { 1.0 })
    }

    /// The rest of its transform, `at · turn · |scale|`, which a mesh of its shape is drawn at.
    #[must_use]
    pub fn shape_transform(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            Vec3::from(self.scale.map(f32::abs)),
            self.orientation(),
            Vec3::from(self.at),
        )
    }

    /// Its `turn`, or its `rotation`, as the cook writes it: see [`orientation`].
    #[must_use]
    pub fn orientation(&self) -> Quat {
        orientation(self.turn, self.rotation)
    }
}

impl Instance {
    /// Its `turn`, or its `rotation`, as the cook writes it: see [`orientation`].
    #[must_use]
    pub fn orientation(&self) -> Quat {
        orientation(self.turn, self.rotation)
    }

    fn cooked(&self) -> CookedInstance {
        let rotation = self.orientation().to_array();
        CookedInstance { mesh: self.mesh, position: self.at, rotation, scale: self.scale }
    }
}

/// How a placement or an instance is turned: by `turn` degrees about +Y, or by `rotation`'s degrees about the
/// zone's axes, applied about Z, then X, then Y (`yaw · pitch · roll`), so `(0, t, 0)` is `turn: t`. A turn
/// goes through [`det`] as it always has, so a zone that says `turn` cooks to the bytes it did before `rotation`
/// was; a rotation through [`det`] too, so a cell's content doesn't hang on a platform's C math library. A
/// document has one or the other, never both ([`ZoneDocument::check`]).
#[must_use]
pub fn orientation(turn: f32, rotation: Option<[f32; 3]>) -> Quat {
    let about = |axis: Vec3, degrees: f32| det::quat_from_axis_angle(axis, degrees.to_radians());
    match rotation {
        None => about(Vec3::Y, turn),
        // The same call as `turn`'s, so a yaw alone is its bits, signed zeros and all, at any angle.
        Some([pitch, yaw, roll]) if pitch == 0.0 && roll == 0.0 => about(Vec3::Y, yaw),
        Some([pitch, yaw, roll]) => {
            det::quat_mul(det::quat_mul(about(Vec3::Y, yaw), about(Vec3::X, pitch)), about(Vec3::Z, roll))
        }
    }
}

impl Light {
    fn bounds(&self) -> Bounds {
        Bounds { min: self.position.map(|v| v - self.range), max: self.position.map(|v| v + self.range) }
    }

    /// The half angle, in degrees, of a beam of it (M6 V10): its spot's outer angle, or
    /// [`POINT_DEGREES`](crate::beams::POINT_DEGREES) straight down from a point light.
    pub fn beam_degrees(&self) -> f32 {
        match self.shape {
            LightShape::Point => crate::beams::POINT_DEGREES,
            LightShape::Spot { outer_degrees, .. } => outer_degrees,
        }
    }

    fn cooked(&self) -> CookedLight {
        CookedLight {
            position: self.position,
            color: self.color,
            intensity: self.intensity,
            range: self.range,
            shape: match self.shape {
                LightShape::Point => CookedLightShape::Point,
                LightShape::Spot { direction, inner_degrees, outer_degrees, shadow } => {
                    CookedLightShape::Spot {
                        direction,
                        inner_angle: inner_degrees.to_radians(),
                        outer_angle: outer_degrees.to_radians(),
                        shadow,
                    }
                }
            },
            at_night: self.at_night,
            // Its phase is its ID's, so two torches side by side gutter apart.
            flicker: self.flicker.map(|flicker| CookedFlicker {
                amplitude: flicker.amplitude,
                rate: flicker.rate,
                seed: Name::new(&self.id).as_u64() as u32,
            }),
        }
    }
}

// These checks read plain values, so the document's and the archive's run the same ones.

/// Whether a value is finite, or what's wrong with it.
pub(crate) fn check_finite(value: f32) -> Result<(), String> {
    if value.is_finite() { Ok(()) } else { Err(format!("{value} isn't finite")) }
}

/// Whether a value is finite and above zero, or what's wrong with it.
pub(crate) fn check_positive(value: f32) -> Result<(), String> {
    if value.is_finite() && value > 0.0 { Ok(()) } else { Err(format!("{value} isn't positive")) }
}

/// Whether a `rotation` beside a `turn` is one a placement may have, or what's wrong with it: finite, and never
/// with a turn, since the two would say one thing twice. A turn of 0 is a turn left out.
pub(crate) fn check_rotation(turn: f32, rotation: Option<[f32; 3]>) -> Result<(), String> {
    let Some(rotation) = rotation else { return Ok(()) };
    if !rotation.iter().all(|degrees| degrees.is_finite()) {
        return Err(format!("{rotation:?} isn't finite"));
    }
    if turn != 0.0 {
        return Err(format!(
            "it has a `turn` of {turn} too: give one or the other (a rotation of (0, {turn}, 0) is that turn)"
        ));
    }
    Ok(())
}

/// Whether a position lies within [`MAX_COORDINATE`], or what's wrong with it.
pub(crate) fn check_position(position: [f32; 3]) -> Result<(), String> {
    if !position.iter().all(|v| v.is_finite()) {
        return Err(format!("{position:?} isn't finite"));
    }
    if position.iter().any(|v| v.abs() > MAX_COORDINATE) {
        return Err(format!("{position:?} lies past {MAX_COORDINATE} m"));
    }
    Ok(())
}

/// Whether a scale is finite with no zero axis, or what's wrong with it. A negative axis mirrors.
pub(crate) fn check_scale(scale: [f32; 3]) -> Result<(), String> {
    if scale.iter().all(|v| v.is_finite() && *v != 0.0) {
        Ok(())
    } else {
        Err(format!("{scale:?} must be finite and nonzero on every axis"))
    }
}

/// Whether a light's color can light anything, or what's wrong with it.
pub(crate) fn check_color(color: [f32; 3]) -> Result<(), String> {
    if color.iter().all(|v| v.is_finite() && *v >= 0.0) && color.iter().any(|v| *v > 0.0) {
        Ok(())
    } else {
        Err(format!("{color:?} must be finite, not negative and not black"))
    }
}

/// Whether a spot's cone is one the renderer takes, or what's wrong with it. Angles are in radians.
pub(crate) fn check_spot(direction: [f32; 3], inner: f32, outer: f32) -> Result<(), String> {
    let length = direction.iter().map(|v| v * v).sum::<f32>();
    if !length.is_finite() || length == 0.0 {
        return Err(format!("direction {direction:?} isn't a direction"));
    }
    let half_turn = std::f32::consts::PI;
    if !(inner.is_finite() && outer.is_finite() && 0.0 <= inner && inner <= outer && outer <= half_turn) {
        return Err(format!("half angles {inner} and {outer} rad must rise from 0 to at most a half turn"));
    }
    Ok(())
}

/// Checks a zone's dressing, its placements, instances and lights, naming the field of the first that's wrong: the
/// zone's own, and each of its layers' by the layer's own fields (M6 T8b). `colliders` says whether the zone names
/// its colliders, which a placement's or an instance's `colliders` name.
pub(crate) fn check_dressing(
    placements: &[Placement],
    instances: &[Instance],
    lights: &[Light],
    colliders: bool,
) -> Result<(), ZoneError> {
    let invalid = |field: String| move |problem: String| ZoneError::invalid(field, problem);
    for (index, placement) in placements.iter().enumerate() {
        let field = |name: &str| format!("placements[{index}].{name}");
        check_position(placement.at).map_err(invalid(field("at")))?;
        check_finite(placement.turn).map_err(invalid(field("turn")))?;
        check_rotation(placement.turn, placement.rotation).map_err(invalid(field("rotation")))?;
        check_scale(placement.scale).map_err(invalid(field("scale")))?;
        if placement.backdrop && placement.split.is_some() {
            return Err(ZoneError::invalid(
                field("split"),
                "a split placement puts pieces in cells: name those for the backdrop in `split.backdrop`",
            ));
        }
        check_claims(&placement.colliders, &field("colliders"), colliders)?;
    }
    for (index, instance) in instances.iter().enumerate() {
        let field = |name: &str| format!("instances[{index}].{name}");
        check_position(instance.at).map_err(invalid(field("at")))?;
        check_finite(instance.turn).map_err(invalid(field("turn")))?;
        check_rotation(instance.turn, instance.rotation).map_err(invalid(field("rotation")))?;
        check_scale(instance.scale).map_err(invalid(field("scale")))?;
        if instance.scale.iter().filter(|&&axis| axis < 0.0).count() % 2 == 1 {
            return Err(ZoneError::invalid(
                field("scale"),
                "a mirrored instance reverses its triangle winding: use a mirrored placement or mesh",
            ));
        }
        check_claims(&instance.colliders, &field("colliders"), colliders)?;
        if instance.far && !instance.backdrop {
            return Err(ZoneError::invalid(
                field("far"),
                "far dressing stands in the backdrop: a cell's proxy would merge what a tier leaves out",
            ));
        }
        if instance.far && !instance.colliders.is_empty() {
            return Err(ZoneError::invalid(
                field("colliders"),
                "far dressing names no collider: a tier that leaves it out would meet what it doesn't draw",
            ));
        }
        if let Some(floats) = instance.floats {
            floats
                .check()
                .map_err(|(name, problem)| ZoneError::invalid(field(&format!("floats.{name}")), problem))?;
        }
    }
    for (index, light) in lights.iter().enumerate() {
        let field = |name: &str| format!("lights[{index}].{name}");
        check_position(light.position).map_err(invalid(field("position")))?;
        check_color(light.color).map_err(invalid(field("color")))?;
        check_positive(light.intensity).map_err(invalid(field("intensity")))?;
        check_positive(light.range).map_err(invalid(field("range")))?;
        if !light.bounds().is_valid() {
            return Err(ZoneError::invalid(field("range"), format!("reaches past {MAX_COORDINATE} m")));
        }
        if let LightShape::Spot { direction, inner_degrees, outer_degrees, .. } = light.shape {
            check_spot(direction, inner_degrees.to_radians(), outer_degrees.to_radians())
                .map_err(invalid(field("shape")))?;
        }
        if let Some(flicker) = &light.flicker {
            flicker
                .check()
                .map_err(|(name, problem)| ZoneError::invalid(field(&format!("flicker.{name}")), problem))?;
        }
        if let Some(beam) = &light.beam {
            beam.check(light.range, light.beam_degrees()).map_err(|(name, problem)| match name {
                "shape" => ZoneError::invalid(field("shape"), problem),
                name => ZoneError::invalid(field(&format!("beam.{name}")), problem),
            })?;
        }
    }
    Ok(())
}

/// What a placement's or an instance's `colliders` (`field`) may name: the zone's colliders (`colliders` says whether
/// it names any), by names that name something, each once. Whether the zone's set has them is the cook's to say.
fn check_claims(claims: &[String], field: &str, colliders: bool) -> Result<(), ZoneError> {
    if !claims.is_empty() && !colliders {
        return Err(ZoneError::invalid(field, "it names colliders, and the zone names no `colliders`"));
    }
    let mut seen = BTreeSet::new();
    for (index, claim) in claims.iter().enumerate() {
        let field = format!("{field}[{index}]");
        check_name(claim).map_err(|problem| ZoneError::invalid(field.clone(), problem))?;
        if !seen.insert(claim.as_str()) {
            return Err(ZoneError::invalid(field, format!("`{claim}` is named twice")));
        }
    }
    Ok(())
}

/// Whether a name or a named event is one a list may hold, or what's wrong with it.
pub(crate) fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("it's empty".to_owned());
    }
    if name.len() > MAX_NAME {
        return Err(format!("{} bytes is longer than the {MAX_NAME} a name may take", name.len()));
    }
    Ok(())
}

/// Whether a path to a document is relative with a file at its end, or what's wrong with it.
pub(crate) fn check_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("it's empty".to_owned());
    }
    if path.starts_with(['/', '\\']) || path.contains(':') {
        return Err(format!("{path:?} isn't a path from the document's directory"));
    }
    Ok(())
}

/// Whether a spline's points make one, or what's wrong with them.
pub(crate) fn check_points(count: usize, point: impl Fn(usize) -> [f32; 3]) -> Result<(), String> {
    if !(2..=MAX_SPLINE_POINTS).contains(&count) {
        return Err(format!("{count} points isn't from 2 to {MAX_SPLINE_POINTS}"));
    }
    (0..count).try_for_each(|index| check_position(point(index)))
}

/// Whether sorted entries' IDs differ: two names can hash to one, however unlikely, and an ID is an
/// identity.
pub(crate) fn check_distinct<'a, T>(
    list: &str,
    sorted: &'a [T],
    id_and_name: impl Fn(&'a T) -> (u64, &'a String),
) -> Result<(), ZoneError> {
    for pair in sorted.windows(2) {
        let [(first, first_name), (second, second_name)] = [id_and_name(&pair[0]), id_and_name(&pair[1])];
        if first == second {
            let problem = format!("`{first_name}` and `{second_name}` hash to one ID: rename one");
            return Err(ZoneError::invalid(list, problem));
        }
    }
    Ok(())
}

/// Whether a list's names are each good and unique, naming the first that isn't.
pub(crate) fn check_names<'a>(list: &str, names: impl Iterator<Item = &'a str>) -> Result<(), ZoneError> {
    let mut seen = BTreeSet::new();
    for (index, name) in names.enumerate() {
        check_name(name).map_err(|problem| ZoneError::invalid(format!("{list}[{index}].name"), problem))?;
        if !seen.insert(name) {
            let problem = format!("`{name}` is the name of an earlier entry, and names are identities");
            return Err(ZoneError::invalid(format!("{list}[{index}].name"), problem));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use bevy_reflect::{GetPath, TypeRegistry};
    use sapphire_serialize::ReflectDocument;

    use super::*;

    const PREFAB: &str = "1ff3290e-5fa9-4f61-b891-2ca6d76b285f";

    fn parse(data: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0), {data}))"#
        ))
    }

    /// Every field of the crate's example, which the module docs repeat.
    fn full() -> ZoneDocument {
        parse(&format!(
            r#"
            placements: [
                (prefab: "{PREFAB}", at: (4.0, 0.0, -9.0), turn: 30.0, colliders: ["crate_0"]),
                (prefab: "{PREFAB}", at: (40.0, 0.0, -9.0), scale: (1.2, 1.2, 1.2), materials: {{"timber": "{PREFAB}"}}),
                (prefab: "{PREFAB}", backdrop: true),
                (prefab: "{PREFAB}", split: Some((backdrop: ["kenney/rock-*"]))),
            ],
            instances: [(mesh: "{PREFAB}", at: (-15.6, 0.0, -15.4), turn: 20.0, colliders: ["tree_0"])],
            lights: [
                (position: (0.3, 2.4, -35.4), color: (1.0, 0.7, 0.4), intensity: 6.0, range: 9.0, at_night: true),
                (
                    position: (0.0, 3.0, 0.0), color: (1.0, 1.0, 1.0), intensity: 1.0, range: 4.0,
                    shape: Spot(direction: (0.0, -1.0, 0.0), inner_degrees: 20.0, outer_degrees: 30.0),
                ),
            ],
            probes: Some("{PREFAB}"),
            day: Some("../lookdev/lookdev_day.ron"),
            rigs: Some("../lookdev/lookdev_light_rigs.ron"),
            colliders: Some("{PREFAB}"),
            spawners: [(name: "player_start", position: (0.0, 0.0, 3.0), yaw_degrees: 180.0, spawns: "player")],
            triggers: [
                (name: "gate", position: (3.2, 1.0, -18.0), volume: Box(half_extents: (3.0, 2.0, 1.0)), event: "gate_entered"),
                (name: "well", position: (0.0, 0.0, 0.0), volume: Sphere(radius: 2.0), event: "well_entered"),
            ],
            checkpoints: [(name: "gate_steps", position: (3.2, 0.0, -14.0), yaw_degrees: 180.0, volume: Sphere(radius: 2.0))],
            splines: [(name: "street_rail", points: [(3.2, 2.0, -20.0), (3.2, 2.5, -40.0)], closed: true)],
            "#
        ))
        .expect("a good document")
    }

    /// A shape is its prefab, its materials and its mirror: where it stands, its turn and its size are the
    /// transform it's drawn at, and the two together are the placement's whole transform.
    #[test]
    fn a_shape_leaves_out_what_its_transform_holds() {
        let document = full();
        let [plain, swapped, ..] = &document.placements[..] else { unreachable!() };
        let moved = Placement { at: [1.0, 2.0, 3.0], turn: 75.0, scale: [2.0, 0.5, 3.0], ..plain.clone() };
        assert_eq!(moved.shape_name(), plain.shape_name());
        assert_ne!(swapped.shape_name(), plain.shape_name(), "it swaps a material");
        let mirrored = Placement { scale: [-2.0, 0.5, 3.0], ..moved.clone() };
        assert_ne!(mirrored.shape_name(), plain.shape_name());
        assert!(plain.shape_name().starts_with("prefab/"));

        let whole = Mat4::from_scale_rotation_translation(
            Vec3::from(mirrored.scale),
            det::quat_from_axis_angle(Vec3::Y, mirrored.turn.to_radians()),
            Vec3::from(mirrored.at),
        );
        let split = mirrored.shape_transform() * Mat4::from_scale(Vec3::from(mirrored.mirror()));
        assert!(split.abs_diff_eq(whole, 1e-5), "{split:?} against {whole:?}");
        assert!(document.has_split());
    }

    #[test]
    fn only_placements_can_reverse_the_mesh_winding() {
        let mut document = full();
        document.placements[0].scale[0] = -1.0;
        for negatives in 0..=3 {
            document.instances[0].scale = std::array::from_fn(|i| if i < negatives { -1.0 } else { 1.0 });
            let layer = crate::ZoneLayer { instances: document.instances.clone(), ..Default::default() };
            for result in [document.check(), layer.check()] {
                if negatives % 2 == 1 {
                    let reason = result.expect_err("mirrored instance").to_string();
                    assert!(reason.contains("instances[0].scale") && reason.contains("mirrored"), "{reason}");
                } else {
                    result.expect("winding preserved");
                }
            }
        }
    }

    #[test]
    fn a_document_round_trips_through_its_text() {
        let document = full();
        let text = sapphire_serialize::to_ron(&document).expect("write");
        assert_eq!(ZoneDocument::from_ron(&text).expect("read"), document);
    }

    /// What the editor's `RonPatch` leans on: a path into a typed document, and the registry's road.
    #[test]
    fn a_document_is_reflected_down_to_its_values() {
        let mut document = full();
        assert_eq!(*document.path::<f32>("placements[1].at[0]").expect("a path"), 40.0);
        assert_eq!(*document.path::<f32>("spawners[0].yaw_degrees").expect("a path"), 180.0);
        *document.path_mut::<f32>("placements[0].turn").expect("a path") = 45.0;
        assert_eq!(document.placements[0].turn, 45.0);

        let mut registry = TypeRegistry::default();
        registry.register::<ZoneDocument>();
        registry.register_type_data::<ZoneDocument, ReflectDocument>();
        let text = sapphire_serialize::to_ron(&document).expect("write");
        let dynamic = sapphire_serialize::from_ron_dynamic(&registry, &text).expect("by its type's name");
        assert_eq!(dynamic.downcast_ref::<ZoneDocument>(), Some(&document));
    }

    #[test]
    fn an_unknown_field_is_an_error_that_names_it() {
        let message = parse("placements: [], spawnerz: []").unwrap_err().to_string();
        assert!(message.contains("spawnerz"), "{message}");
        let prefab = format!(r#"placements: [(prefab: "{PREFAB}", att: (0.0, 0.0, 0.0))]"#);
        let message = parse(&prefab).unwrap_err().to_string();
        assert!(message.contains("att"), "{message}");
    }

    #[test]
    fn every_check_names_the_field() {
        type Tamper = fn(&mut ZoneDocument);
        let cases: [(&str, Tamper); 41] = [
            ("grid.cell_size", |d| d.grid.cell_size = 1.0),
            ("placements[1].id", |d| d.placements[1].id = d.placements[0].id.clone()),
            ("lights[1].id", |d| d.lights[1].id = d.placements[2].id.clone()),
            ("instances[0].id", |d| d.instances[0].id.clear()),
            ("placements[2].id", |d| d.placements[2].id = "x".repeat(MAX_NAME + 1)),
            ("placements[0].rotation", |d| d.placements[0].rotation = Some([0.0, 30.0, 0.0])),
            ("instances[0].rotation", |d| {
                (d.instances[0].turn, d.instances[0].rotation) = (0.0, Some([f32::NAN; 3]))
            }),
            ("grid.cell_size", |d| d.grid.cell_size = f32::NAN),
            ("placements[1].at", |d| d.placements[1].at[2] = f32::INFINITY),
            ("placements[0].at", |d| d.placements[0].at[0] = 20_000.0),
            ("placements[0].turn", |d| d.placements[0].turn = f32::NAN),
            ("placements[1].scale", |d| d.placements[1].scale[1] = 0.0),
            ("placements[3].split", |d| d.placements[3].backdrop = true),
            ("placements[0].colliders[1]", |d| d.placements[0].colliders = vec!["post".to_owned(); 2]),
            ("placements[0].colliders", |d| (d.colliders, d.navigation) = (None, None)),
            ("instances[0].colliders[0]", |d| d.instances[0].colliders = vec![String::new()]),
            ("instances[0].at", |d| d.instances[0].at[1] = f32::NAN),
            ("instances[0].scale", |d| d.instances[0].scale = [0.0; 3]),
            ("instances[0].floats.size", |d| d.instances[0].floats = Some(Floats { size: 0.0, tether: 0.0 })),
            ("instances[0].floats.tether", |d| {
                d.instances[0].floats = Some(Floats { size: 1.0, tether: 99.0 })
            }),
            ("instances[0].far", |d| d.instances[0].far = true),
            ("instances[0].colliders", |d| {
                let instance = &mut d.instances[0];
                (instance.far, instance.backdrop, instance.colliders) = (true, true, vec!["post".to_owned()])
            }),
            ("lights[0].color", |d| d.lights[0].color = [0.0; 3]),
            ("lights[0].range", |d| d.lights[0].range = 0.0),
            ("lights[1].shape", |d| {
                d.lights[1].shape = LightShape::Spot {
                    direction: [0.0; 3],
                    inner_degrees: 1.0,
                    outer_degrees: 2.0,
                    shadow: false,
                };
            }),
            ("lights[1].shape", |d| {
                d.lights[1].shape = LightShape::Spot {
                    direction: [1.0; 3],
                    inner_degrees: 40.0,
                    outer_degrees: 20.0,
                    shadow: false,
                };
            }),
            ("day", |d| d.day = Some("/etc/day.ron".to_owned())),
            ("spawners[0].name", |d| d.spawners[0].name.clear()),
            ("spawners[0].spawns", |d| d.spawners[0].spawns = "x".repeat(MAX_NAME + 1)),
            ("spawners[0].yaw_degrees", |d| d.spawners[0].yaw_degrees = f32::NAN),
            ("spawners[0].patrol", |d| d.spawners[0].patrol = Some("no_such_spline".to_owned())),
            ("spawners[0].patrol", |d| {
                d.navigation = None;
                d.spawners[0].patrol = Some("street_rail".to_owned());
            }),
            ("triggers[1].name", |d| d.triggers[1].name = "gate".to_owned()),
            ("triggers[1].volume", |d| d.triggers[1].volume = Volume::Sphere { radius: 0.0 }),
            ("triggers[0].event", |d| d.triggers[0].event.clear()),
            ("checkpoints[0].name", |d| d.checkpoints[0].name.clear()),
            ("checkpoints[0].position", |d| d.checkpoints[0].position[2] = f32::INFINITY),
            ("checkpoints[0].yaw_degrees", |d| d.checkpoints[0].yaw_degrees = f32::NAN),
            ("checkpoints[0].volume", |d| {
                d.checkpoints[0].volume = Volume::Box { half_extents: [1.0, 0.0, 1.0] }
            }),
            ("checkpoints[1].name", |d| d.checkpoints.push(d.checkpoints[0].clone())),
            ("splines[0].points", |d| d.splines[0].points.truncate(1)),
        ];
        for (field, tamper) in cases {
            let mut document = full();
            tamper(&mut document);
            let message = document.check().expect_err(field).to_string();
            assert!(message.contains(&format!("`{field}`")), "`{message}` must name `{field}`");
        }
    }

    /// Lights' beams (M6 V10) cook into the presentation, each with its light, and a bad one is refused naming its
    /// field; a zone holds at most [`MAX_BEAMS`].
    #[test]
    fn a_beam_cooks_with_its_light_and_a_bad_one_names_its_field() {
        // What it cooks without a pack's geometry: no instance, probe or exit to bake for.
        let bare = || {
            let mut document = full();
            document.instances.clear();
            document.reflections.clear();
            document.exits.clear();
            document
        };
        let beamed = || {
            let mut document = bare();
            for light in &mut document.lights {
                light.beam = Some(LightBeam { length: 3.0, ..LightBeam::default() });
            }
            document
        };
        let zone = beamed().cook(ZoneGeometry::default()).expect("cooks");
        let bytes = zone.to_cooked().expect("writes");
        let read = Zone::read(&bytes).expect("reads");
        let presentation = &read.presentation;
        assert_eq!(presentation.beams.len(), 2);
        for (index, light) in presentation.lights.iter().enumerate() {
            let beam = presentation.beam_of(index).expect("each light has its beam");
            assert_eq!((beam.light.to_native() as usize, beam.length.to_native()), (index, 3.0));
            let spot = matches!(light.shape(), CookedLightShape::Spot { .. });
            let degrees = if spot { 30.0 } else { crate::beams::POINT_DEGREES };
            assert!(
                (light.beam_degrees() - degrees).abs() < 1e-4,
                "{} against {degrees}",
                light.beam_degrees()
            );
        }
        assert!(bare().cook(ZoneGeometry::default()).expect("cooks").presentation.beams.is_empty());

        type Tamper = fn(&mut LightBeam);
        let cases: [(&str, usize, Tamper); 7] = [
            ("lights[0].beam.length", 0, |beam| beam.length = 0.0),
            ("lights[1].beam.length", 1, |beam| beam.length = 4.5),
            ("lights[0].beam.radius", 0, |beam| beam.radius = 3.5),
            ("lights[1].beam.softness", 1, |beam| beam.softness = 1.5),
            ("lights[0].beam.strength", 0, |beam| beam.strength = 0.0),
            ("lights[1].beam.strength", 1, |beam| beam.strength = f32::NAN),
            ("lights[0].beam.radius", 0, |beam| beam.radius = -0.1),
        ];
        for (field, light, tamper) in cases {
            let mut document = beamed();
            tamper(document.lights[light].beam.as_mut().expect("beamed"));
            let message = document.check().expect_err(field).to_string();
            assert!(message.contains(&format!("`{field}`")), "`{message}` must name `{field}`");
        }
        // A cone wider than a beam follows.
        let mut wide = beamed();
        wide.lights[1].shape = LightShape::Spot {
            direction: [0.0, -1.0, 0.0],
            inner_degrees: 40.0,
            outer_degrees: 80.0,
            shadow: false,
        };
        let message = wide.check().expect_err("too wide").to_string();
        assert!(message.contains("`lights[1].shape`"), "{message}");
        // And a zone of more beams than it may hold.
        let mut many = beamed();
        let lamp = many.lights[0].clone();
        many.lights.extend((0..MAX_BEAMS).map(|i| Light {
            id: format!("lamp-{i}"),
            position: [i as f32, 2.4, -35.4],
            ..lamp.clone()
        }));
        let message = many.check().expect_err("too many").to_string();
        assert!(
            message.contains(&format!("lights[{MAX_BEAMS}].beam")) && message.contains("beams"),
            "{message}"
        );
        wide.lights[1].shape = LightShape::Spot {
            direction: [0.0, -1.0, 0.0],
            inner_degrees: 0.0,
            outer_degrees: 0.0,
            shadow: false,
        };
        assert!(wide.check().unwrap_err().to_string().contains("above 0"));
        wide.lights[1].beam = None;
        wide.check().unwrap();
    }

    #[test]
    fn source_checks_light_reach_explicit_shelter_and_floater_capacity() {
        let mut zone = parse("").unwrap();
        zone.grid.cell_size = 10.25;
        zone.check().unwrap();
        zone.shelter = true;
        assert!(zone.check().unwrap_err().to_string().contains("shelter texels"));
        zone.grid.cell_size = 64.0;
        let mut lamp = full().lights[0].clone();
        lamp.position = [MAX_COORDINATE - 1.0, 0.0, 0.0];
        lamp.backdrop = true;
        lamp.range = 1.0;
        zone.lights.push(lamp);
        zone.check().unwrap();
        zone.lights[0].range = 2.0;
        assert!(zone.check().unwrap_err().to_string().contains("lights[0].range"));
        zone.lights.clear();
        let mut instance = full().instances[0].clone();
        instance.colliders.clear();
        instance.floats = Some(Floats { size: 1.0, tether: 0.0 });
        zone.instances =
            (0..=MAX_FLOATERS).map(|n| Instance { id: format!("boat-{n}"), ..instance.clone() }).collect();
        assert!(zone.check().unwrap_err().to_string().contains(&format!("instances[{MAX_FLOATERS}].floats")));
        zone.instances.pop();
        zone.check().unwrap();
    }

    #[test]
    fn a_stable_id_is_its_names_hash_whatever_the_order_or_company() {
        let simulation = full().simulation().expect("cooks");
        let id = Name::new("gate").as_u64();
        assert!(simulation.triggers.iter().any(|trigger| trigger.id == id));

        let mut reordered = full();
        reordered.triggers.reverse();
        reordered.triggers.push(Trigger { name: "new".to_owned(), ..reordered.triggers[0].clone() });
        let more = reordered.simulation().expect("cooks");
        let of = |simulation: &ZoneSimulation, name: &str| {
            simulation.triggers.iter().find(|trigger| trigger.name == name).expect("there").id
        };
        assert_eq!(of(&more, "gate"), of(&simulation, "gate"));
        assert_eq!(of(&more, "well"), of(&simulation, "well"));
    }

    #[test]
    fn an_exit_names_itself_and_where_it_arrives() {
        let exit = |name: &str, arrive: &str| Exit {
            name: name.to_owned(),
            to: PREFAB.parse().expect("an ID"),
            arrive: arrive.to_owned(),
            prefetch: false,
        };
        let mut document = full();
        document.exits = vec![exit("to_market", "player_start"), exit("to_docks", "player_start")];
        document.check().expect("good");

        let text = sapphire_serialize::to_ron(&document).expect("write");
        assert!(!text.contains("prefetch"), "left out unless asked: {text}");
        assert_eq!(ZoneDocument::from_ron(&text).expect("read"), document);

        document.exits[1].name = "to_market".to_owned();
        let message = document.check().expect_err("twice").to_string();
        assert!(message.contains("exits"), "{message}");

        document.exits[1] = exit("to_docks", "");
        let message = document.check().expect_err("nowhere").to_string();
        assert!(message.contains("exits[1].arrive"), "{message}");

        document.exits[1] = exit("to_docks", "player_start");
        let geometry = ZoneGeometry { exit_packs: vec!["zone_a".to_owned()], ..ZoneGeometry::default() };
        document.placements.clear();
        document.lights.clear();
        document.instances.clear();
        document.colliders = None;
        let message = document.cook(geometry).expect_err("short a pack").to_string();
        assert!(message.contains("1 packs for 2 exits"), "{message}");
        let geometry =
            ZoneGeometry { exit_packs: vec!["zone_a".to_owned(), String::new()], ..ZoneGeometry::default() };
        assert!(document.cook(geometry).unwrap_err().to_string().contains("to_docks"));
    }

    #[test]
    fn a_collision_names_both_entries() {
        let names = ["east".to_owned(), "west".to_owned()];
        let error = check_distinct("rooms", &names, |name| (7, name)).unwrap_err().to_string();
        assert!(error.contains("east") && error.contains("west"), "{error}");
    }

    #[test]
    fn what_stands_in_a_cell_stays_near_it_or_goes_in_the_backdrop() {
        let mut document = full();
        document.lights.clear();
        let cell = document.place_of(document.instances[0].at, false);
        let wide = Bounds { min: [-100.0, 0.0, -30.0], max: [0.0, 10.0, 0.0] };
        let geometry = ZoneGeometry { instances: vec![wide], ..ZoneGeometry::default() };
        let message = document.cook(geometry.clone()).expect_err("too wide").to_string();
        assert!(message.contains("`instances[0]`") && message.contains("backdrop"), "{message}");
        assert!(matches!(cell, Place::Cell(_)));

        document.instances[0].backdrop = true;
        let zone = document.cook(geometry.clone()).expect("the backdrop may be any size");
        let mut geometry = geometry;
        geometry.proxies.insert(Place::Backdrop, PREFAB.parse().unwrap());
        assert!(document.cook(geometry).unwrap_err().to_string().contains("proxies"));
        assert!(zone.presentation.cells.is_empty());
        let backdrop = zone.presentation.backdrop.expect("holds it");
        assert_eq!((backdrop.first_instance, backdrop.instance_count), (0, 1));
    }

    #[test]
    fn what_a_document_gets_wrong_about_navigation_is_named() {
        let spawner = r#"spawners: [(name: "start", position: (0.0, 0.0, 0.0), spawns: "player")],"#;
        let colliders = format!(r#"colliders: Some("{PREFAB}"),"#);
        let area = "min: (-8.0, -8.0), max: (8.0, 8.0)";
        parse(&format!("{colliders} {spawner} navigation: Some(({area})),")).expect("a good one");
        parse(&format!("{colliders} navigation: Some(({area}, seeds: [(1.0, 0.0, 1.0)])),"))
            .expect("a seed will do");
        let cases = [
            (format!("{spawner} navigation: Some(({area})),"), "`navigation`"),
            (format!("{colliders} navigation: Some(({area})),"), "`navigation`"),
            (
                format!("{colliders} {spawner} navigation: Some((min: (8.0, -8.0), max: (8.0, 8.0))),"),
                "`navigation.min`",
            ),
            (
                format!("{colliders} {spawner} navigation: Some((min: (-8.0, 9.0), max: (8.0, 8.0))),"),
                "`navigation.min`",
            ),
            (
                format!("{colliders} {spawner} navigation: Some((min: (-1e9, -8.0), max: (8.0, 8.0))),"),
                "`navigation.min`",
            ),
            (
                format!("{colliders} {spawner} navigation: Some((min: (-8.0, -8.0), max: (8.0, inf))),"),
                "`navigation.max`",
            ),
            (
                format!("{colliders} {spawner} navigation: Some(({area}, seeds: [(0.0, NaN, 0.0)])),"),
                "`navigation.seeds[0]`",
            ),
        ];
        for (data, expected) in cases {
            let message = parse(&data).expect_err(&data).to_string();
            assert!(message.contains(expected), "{data}: `{message}` must say `{expected}`");
        }
    }

    #[test]
    fn a_navmesh_is_there_if_and_only_if_the_document_asks() {
        let mut document = full();
        document.placements.clear();
        document.lights.clear();
        document.instances.clear();
        document.navigation = None;
        let id: AssetId = PREFAB.parse().expect("an ID");
        let with = ZoneGeometry { navigation: Some(id), ..ZoneGeometry::default() };
        assert!(document.cook(with.clone()).is_err(), "made one nobody asked for");
        assert_eq!(document.cook(ZoneGeometry::default()).expect("cooks").simulation.navigation, None);

        document.colliders = Some(id);
        document.navigation = Some(ZoneNavigation { min: [-8.0; 2], max: [8.0; 2], seeds: vec![[0.0; 3]] });
        assert!(document.cook(ZoneGeometry::default()).is_err(), "asked for one and none came");
        assert_eq!(document.cook(with).expect("cooks").simulation.navigation, Some(id));
    }

    /// The `reflections` module's example, and what a document can get wrong about its probes: each names
    /// its field, more than [`reflections::MAX_PROBES`] says why, and the cooked zone names the asset baked
    /// of them exactly when the document places some.
    #[test]
    fn reflection_probes_are_checked_and_named_by_the_cooked_zone() {
        let probe = |name: &str, x: f32| {
            format!(
                "(name: \"{name}\", position: ({x}, 1.6, 0.0), parallax: (min: ({}, 0.0, -4.0), max: ({}, 4.0, 4.0)))",
                x - 4.0,
                x + 4.0
            )
        };
        let document = parse(&format!("reflections: [{}, {}]", probe("hall", -24.0), probe("yard", 8.0)))
            .expect("a good document");
        assert_eq!(document.reflections[1].parallax.max, [12.0, 4.0, 4.0]);
        let text = sapphire_serialize::to_ron(&document).expect("write");
        assert_eq!(ZoneDocument::from_ron(&text).expect("read"), document);
        assert!(
            !sapphire_serialize::to_ron(&full()).expect("write").contains("reflections"),
            "left out with none"
        );

        type Tamper = fn(&mut ZoneDocument);
        let cases: [(&str, Tamper); 6] = [
            ("reflections[1].name", |d| d.reflections[1].name = "hall".to_owned()),
            ("reflections[0].name", |d| d.reflections[0].name.clear()),
            ("reflections[0].position", |d| d.reflections[0].position[1] = f32::NAN),
            ("reflections[1].parallax", |d| d.reflections[1].position[0] = 20.0),
            ("reflections[1].parallax", |d| d.reflections[1].parallax.max[1] = 0.05),
            ("reflections[0].parallax.min", |d| d.reflections[0].parallax.min[2] = f32::NEG_INFINITY),
        ];
        for (field, tamper) in cases {
            let mut tampered = document.clone();
            tamper(&mut tampered);
            let message = tampered.check().expect_err(field).to_string();
            assert!(message.contains(&format!("`{field}`")), "`{message}` must name `{field}`");
        }
        let mut crowded = document.clone();
        crowded.reflections = (0..=reflections::MAX_PROBES)
            .map(|index| ReflectionProbe {
                name: format!("probe_{index}"),
                ..document.reflections[0].clone()
            })
            .collect();
        let message = crowded.check().expect_err("43 probes").to_string();
        assert!(
            message.contains("`reflections`") && message.contains("43 probes") && message.contains("42"),
            "{message}"
        );
        crowded.reflections.pop();
        crowded.check().expect("42 probes are a zone's most");

        let id: AssetId = PREFAB.parse().expect("an ID");
        let baked = ZoneGeometry { reflections: Some(id), ..ZoneGeometry::default() };
        assert!(document.cook(ZoneGeometry::default()).is_err(), "placed some and none were baked");
        assert_eq!(document.cook(baked.clone()).expect("cooks").presentation.reflections, Some(id));
        let mut none = document;
        none.reflections.clear();
        assert!(none.cook(baked).is_err(), "baked some nobody placed");
        assert_eq!(none.cook(ZoneGeometry::default()).expect("cooks").presentation.reflections, None);
    }

    /// Ambient characters are presentation in an asset of their own: a document with them cooks the very zone
    /// one without them does, byte for byte, so its digest and every replay stand still; its checks name the
    /// field under `ambient`; and it reads back from its text.
    #[test]
    fn ambient_characters_leave_the_cooked_zone_alone() {
        let mut without = full();
        without.placements.clear();
        without.lights.clear();
        without.instances.clear();
        let mut with = without.clone();
        with.ambient = Some(crate::ambient::tests::example());
        with.check().expect("good");
        let text = sapphire_serialize::to_ron(&with).expect("write");
        assert_eq!(ZoneDocument::from_ron(&text).expect("read"), with);
        assert!(
            !sapphire_serialize::to_ron(&without).expect("write").contains("ambient"),
            "left out with none"
        );

        let geometry = ZoneGeometry::default();
        let (cooked, plain) =
            (with.cook(geometry.clone()).expect("cooks"), without.cook(geometry).expect("cooks"));
        assert_eq!(cooked, plain);
        assert_eq!(
            cooked.to_cooked().expect("bytes").as_slice(),
            plain.to_cooked().expect("bytes").as_slice()
        );
        assert!(with.cook_ambient().expect("cooks").is_some());
        assert_eq!(without.cook_ambient().expect("cooks"), None);

        with.ambient.as_mut().expect("there").posts[0].position[1] = f32::NAN;
        let message = with.check().expect_err("not finite").to_string();
        assert!(message.contains("`ambient.posts[0].position`"), "{message}");
    }
}
