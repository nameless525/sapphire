//! Zones as plain data: what the cooker, the simulation and the world agree on (spec §5.21).
//!
//! A zone is a cooked level: geometry cut into cells on a grid, the lights and probes that light it,
//! its spawners, triggers, checkpoints and rails, and references to its collision, navigation and
//! encounters. This crate holds the document and the cooked form and nothing that acts on them, so the
//! cooker can link it without a renderer, a world or a physics engine (#74's lesson), and a replay can
//! link it without a GPU.
//!
//! # Owns
//!
//! - **The document** ([`document`]): `.zone.ron`, [`ZoneDocument`], and its checks, which name the
//!   field.
//! - **IDs** ([`ids`], M6 T8a): what its placements, instances, lights, atmosphere and wind volumes and placed
//!   effects are called, which
//!   an editor selects them by and the cook never reads.
//! - **The grid** ([`grid`]): which [`Place`] a position is in, and how far past it a place's content
//!   may reach.
//! - **The cooked format** ([`cooked`]): [`Zone`], an rkyv archive (`.szone`), read in place, split
//!   into what the simulation reads ([`ZoneSimulation`]) and what only presentation does
//!   ([`ZonePresentation`]).
//! - **The digest** ([`ArchivedZone::simulation_digest`]): what a replay pins.
//! - **A zone's air** ([`look`], M5 M6): its wind, weather and fog, beside its day, rigs, probes and sky in
//!   [`ZonePresentation`].
//! - **Reflection probes** ([`reflections`], M5 L2): where a zone's reflections are baked from and the box
//!   each is corrected against, at most [`reflections::MAX_PROBES`]. The cooked zone names the asset the cook
//!   bakes of them (`sapphire_assets::reflections`).
//! - **Ambient characters** ([`ambient`], M5 C10): who stands about a zone and walks it, as presentation
//!   alone, cooked to an asset of the zone's own (`.sambient`) beside its cells, never into [`Zone`].
//! - **Water** ([`water`], M6 W2): lakes, rivers and the sea, their volumes in [`ZoneSimulation`] and their
//!   surfaces in [`ZonePresentation`], and [`WaterVolumes::at`], the query a fixed step may ask; a river's
//!   stretches, falls and effect sites in its surface (M6 H3a, [`water::river`]).
//! - **Rooms** ([`rooms`], M6 U5): where a zone's sound takes a reverb, each a volume with a priority, a reverb
//!   of the mix's, an outdoor flag and a fade, in [`ZonePresentation`] alone.
//! - **A weather plan** ([`weather`], M6 W8a): which of a weather document's states a zone's sky shows by
//!   the hour (a seeded schedule) and by place (regions), in [`ZonePresentation`] alone.
//! - **The volume shape** ([`shape`], M6 W8a): [`ZoneShape`], the one shape a zone places a volume of air by
//!   (a sphere, or a box or an ellipsoid turned about +Y), which the world measures distances from.
//! - **Atmosphere volumes** ([`atmosphere`], M6 V1): places with a look of their own, each a [`ZoneShape`]
//!   naming a partial day (a biome preset or the zone's own) with a blend, in [`ZonePresentation`] alone.
//! - **Beams** ([`beams`], M6 V10): a soft cone of a light's light in the air, a lamp's or a window's, an optional
//!   part of a [`Light`], at most [`MAX_BEAMS`] a zone, in [`ZonePresentation`] alone.
//! - **Wind volumes** ([`wind_volumes`], M6 Y1b): spheres of local air, each a draught, a vortex or a burst that
//!   maps one to one onto the wind field's own kinds (`sapphire_look::wind::WindVolume`), at most
//!   [`wind_volumes::MAX_WIND_VOLUMES`], in [`ZonePresentation`] alone.
//! - **Floaters** ([`floaters`], M6 H5): which of a zone's instances ride the water, and how (a footprint and a
//!   tether), in [`ZonePresentation`] alone.
//! - **Fog volumes** ([`fog_volumes`], M6 V2): local fog, each a density inside a [`ZoneShape`] with a colour, a
//!   falloff with height and a soft edge, which the frame's fog takes along every view ray through it, at most
//!   [`fog_volumes::MAX_FOG_VOLUMES`], in [`ZonePresentation`] alone.
//! - **Surfaces** ([`surfaces`], M6 A6): kinds of ground, each collider's by its name and the terrain's, with a
//!   print each may leave, which a footstep's cue switches on and V7's footprints read, in [`ZonePresentation`] alone.
//! - **Grapple anchors** ([`anchors`], M6 A18): points a fighter in the air grapples to, each with a reach and
//!   an optional cone it's grappled from, in [`ZoneSimulation`], the digest taking them only where a zone has some.
//! - **Props** ([`props`], M7 D3b): `.prop.ron`, [`PropKind`], and the crates and barrels of each kind a zone places: what
//!   the solver needs of each in [`ZoneSimulation`], the digest taking them only where a zone has some, and its mesh
//!   and sound in [`ZonePresentation`].
//! - **Sounds** ([`sounds`], M6 U7): a zone's ambience, looped emitters at points, looped beds over a
//!   [`ZoneShape`] and scatterers of seeded one-shots, each by a cue and an optional window of hours, in
//!   [`ZonePresentation`] alone.
//! - **Placed effects** ([`effects`], M6 N9): effects of the world's library a zone places, each in its cell (or
//!   the backdrop), looped or once and in an optional window of hours, which the world plays while their place is
//!   active, in [`ZonePresentation`] alone.
//! - **Ambience** ([`ambience`], M6 V9): `.ambience.ron`, [`Ambience`], a kind of mote by a stateless effect's name
//!   and where and when it plays (`.sambience`), named by a zone and by its atmosphere volumes, its terms held in
//!   [`ZonePresentation`] alone.
//! - **Shelter** ([`shelter`], M6 W6): a cell's heights of the highest static occluder (`.sshelter`), cooked for a
//!   zone whose weather may let rain or snow fall, which rain and snow stop at, in [`ZonePresentation`] alone.
//! - **Foliage** ([`foliage`], M6 G1a): `.foliage.ron`, [`FoliageDocument`], its cooked kinds (`.sfoliage`)
//!   and a cell's scatter set (`.sscatter`) of 16-byte instances with stable IDs, and the pure placement a cook
//!   makes them by ([`foliage::place_rules`], [`foliage::place_grass`]). A zone names one by its `foliage`;
//!   its sets are presentation alone, but a tree's trunk joins the zone's colliders (G1b).
//! - **Terrain** ([`terrain`], M6 W12a): `.terrain.ron`, [`TerrainDocument`], a binary tile a cell
//!   ([`terrain::tile`]: its file, its control map's bits, its cooked `.sterrain` and its halving for the phones),
//!   the layer table (`.terrainlayers.ron`, cooked `.sterrainlayers`), and both halves a cook makes: a field of
//!   every cell's heights and holes in [`ZoneSimulation`], the same on every cook, and a tile a cell at the cook's
//!   spacing in [`ZonePresentation`]. A zone names one by its `terrain`.
//! - **Encounters** ([`encounter`], M3 B2): `.encounter.ron`, [`EncounterDocument`], and its cooked form
//!   (`.sencounter`), which a zone lists.
//! - **Prefabs** ([`prefab`], M6 T4): `.assembly.ron`, [`Assembly`], as plain data: what a zone places as a
//!   prefab, and what the cooker builds into a mesh.
//! - **The probe grid** ([`probe_grid`], M6 T21b): `.probes.ron`, [`ProbeGridDocument`], as plain data: the box a
//!   zone's ambient probes fill, how each cook bakes them and the meshes they see, which a zone names by its `probes`
//!   and the cooker bakes into a `.sprobe`.
//!
//! # Does not own
//!
//! - Reading sources and sidecars, merging placed pieces into a mesh per cell, cache keys and packs:
//!   `sapphire_pipeline`'s `zone` module; building a prefab's triangles, its `assembly` module; baking a probe grid,
//!   its `probes` module.
//! - Asset kinds and residency: `sapphire_assets`, which reads this crate's format as
//!   `AssetKind::Zone`.
//! - Activating cells: `sapphire_world`. Spawning, firing triggers and running encounters:
//!   `sapphire_gameplay`.
//!
//! # The simulation streams nothing
//!
//! A zone's colliders, spawners, triggers, navmesh and encounters load before its first step
//! and stay (m3-plan §3). So they are a zone's *hard* references, which loading it loads
//! ([`ArchivedZone::references`]), and the cells' meshes are *soft* ones, which it only names
//! ([`ArchivedZone::presentation_references`]), for the world to ask for and let go of.
//!
//! # Determinism
//!
//! What the simulation reads is parsed from decimal text and copied, with nothing computed from it but
//! hashes, a water body's bounds (comparisons, a halving and a subtraction, each correctly rounded) and a
//! prop's turn ([`orientation`](document::orientation), on `sapphire_math::det`),
//! so it cooks to the same values on every OS and architecture, and the digest hashes values,
//! not an archive's layout. Presentation's bounds are computed from geometry, whose cook goes through
//! each platform's C math library, so they stay out of the digest and may differ by a few bits.
//! `[simulation]` in `xtask/layers.toml` holds this crate to the simulation's `clippy.toml`.

pub mod ambience;
pub mod ambient;
pub mod anchors;
pub mod atmosphere;
pub mod beams;
pub mod built;
pub mod cooked;
pub mod document;
pub mod effects;
pub mod encounter;
pub mod floaters;
pub mod fog_volumes;
pub mod foliage;
pub mod grid;
pub mod ids;
pub mod layers;
pub mod look;
pub mod prefab;
pub mod probe_grid;
pub mod props;
pub mod reflections;
pub mod rooms;
pub mod shape;
pub mod shelter;
pub mod sounds;
pub mod surfaces;
pub mod terrain;
pub mod water;
pub mod weather;
pub mod wind_volumes;

pub use ambience::{
    AMBIENCE_EXTENSION, Ambience, ArchivedAmbience, ArchivedCookedZoneAmbience, CookedAmbienceKind,
    CookedVolumeAmbience, CookedZoneAmbience, Falling,
};
pub use ambient::{
    AMBIENT_EXTENSION, AMBIENT_PART, Ambient, ArchivedAmbient, ArchivedCookedCastMember, ArchivedCookedPost,
    ArchivedCookedWalk, CastMember, CookedCastMember, CookedPost, CookedWalk, Post, Walk, ZoneAmbient,
};
pub use anchors::{AnchorFacing, ArchivedCookedAnchor, CookedAnchor, GrappleAnchor};
pub use atmosphere::{
    ArchivedCookedAtmosphere, ArchivedCookedAtmosphereVolume, AtmosphereVolume, CookedAtmosphere,
    CookedAtmosphereVolume,
};
pub use beams::{ArchivedCookedBeam, CookedBeam, LightBeam, MAX_BEAMS};
pub use built::{BuildZone, BuiltZone};
pub use cooked::{
    ArchivedCookedCheckpoint, ArchivedCookedExit, ArchivedCookedInstance, ArchivedCookedLight,
    ArchivedCookedLightShape, ArchivedCookedPatrol, ArchivedCookedSpawner, ArchivedCookedSpline,
    ArchivedCookedTrigger, ArchivedCookedVolume, ArchivedPlaceContents, ArchivedZone, ArchivedZoneCell,
    ArchivedZonePresentation, ArchivedZoneSimulation, CookedCheckpoint, CookedExit, CookedFlicker,
    CookedInstance, CookedLight, CookedLightShape, CookedPatrol, CookedScatterCell, CookedSpawner,
    CookedSpline, CookedTrigger, CookedVolume, CookedZoneFoliage, PlaceContents, ZONE_EXTENSION, Zone,
    ZoneCell, ZonePresentation, ZoneSimulation,
};
pub use document::{
    Checkpoint, Exit, Instance, Light, LightFlicker, LightShape, MAX_FLICKER_RATE, Placement, Spawner,
    Spline, Split, Trigger, Volume, ZoneDocument, ZoneError, ZoneGeometry, ZoneNavigation,
};
pub use effects::{ArchivedCookedEffect, CookedEffect, EffectPlacement, MAX_EFFECTS};
pub use encounter::{
    ArchivedCookedWave, ArchivedEncounter, ArchivedWaveStart, CookedWave, ENCOUNTER_EXTENSION, Encounter,
    EncounterDocument, MAX_FACTION, MAX_TOKENS, MAX_WAVE_SPAWNS, MAX_WAVES, Wave, WaveStart,
};
pub use floaters::{ArchivedCookedFloater, CookedFloater, Floats};
pub use fog_volumes::{
    ArchivedCookedFogVolume, CARRIED_DARKNESS, CookedFogVolume, MAX_FOG_COLOR, MAX_FOG_DENSITY,
    MAX_FOG_FALLOFF, MAX_FOG_VOLUMES, ZoneFogVolume,
};
pub use foliage::{
    ArchivedFoliage, ArchivedScatterSet, FOLIAGE_EXTENSION, Foliage, FoliageDocument, SCATTER_EXTENSION,
    ScatterInstance, ScatterSet,
};
pub use grid::{Bounds, CellCoord, Grid, MAX_COORDINATE, Place};
pub use ids::IdList;
pub use layers::{LAYER_SUFFIX, ZoneLayer};
pub use look::{
    ArchivedZoneFog, ArchivedZoneFroxels, ArchivedZoneWeather, ArchivedZoneWind, ZoneFog, ZoneFroxels,
    ZoneWeather, ZoneWind,
};
pub use prefab::Assembly;
pub use probe_grid::ProbeGridDocument;
pub use props::{
    ArchivedCookedProp, ArchivedCookedPropLook, CookedProp, CookedPropLook, MAX_PROPS, PropKind, PropShape,
    ZoneProp,
};
pub use reflections::{ParallaxBox, ReflectionProbe};
pub use rooms::{ArchivedCookedRoom, CookedRoom, ZoneRoom};
pub use shape::{ArchivedZoneShape, ZoneShape};
pub use shelter::{
    ArchivedCookedShelterCell, ArchivedCookedZoneShelter, ArchivedShelterTile, CookedShelterCell,
    CookedZoneShelter, SHELTER_EXTENSION, ShelterTile,
};
pub use sounds::{
    ArchivedCookedSoundBed, ArchivedCookedSoundEmitter, ArchivedCookedSoundScatterer,
    ArchivedCookedZoneSounds, ArchivedHours, CookedSoundBed, CookedSoundEmitter, CookedSoundScatterer,
    CookedZoneSounds, Hours, SoundBed, SoundEmitter, SoundScatterer, ZoneSounds,
};
pub use surfaces::{
    ArchivedCookedSurfaces, ArchivedPrint, ArchivedRefill, ColliderSurface, CookedColliderSurface,
    CookedLayerSurface, CookedSurfaceKind, CookedSurfaces, GroundKind, LayerSurface, MAX_PRINT_LIFETIME,
    MAX_SURFACE_KINDS, PRINT_SHAPES, Print, Refill, SurfaceKind, SurfaceMap, ZoneSurfaces,
};
pub use terrain::{
    ArchivedTerrainLayers, ArchivedTerrainTile, GroundLayers, TERRAIN_LAYERS_EXTENSION,
    TERRAIN_TILE_EXTENSION, TerrainDocument, TerrainLayers, TerrainLayersDocument, TerrainTile,
};
pub use water::{
    ArchivedCookedWaterSurface, ArchivedCookedWaterVolume, ArchivedWaterMesh, CookedRiver,
    CookedWaterSurface, CookedWaterVolume, FallSheet, Floor, RiverPoint, WATER_MESH_EXTENSION, WaterBody,
    WaterColumn, WaterKind, WaterMesh, WaterSample, WaterShape, WaterSite, WaterSiteKind, WaterSurface,
    WaterVolume, WaterVolumes,
};
pub use weather::{
    ArchivedCookedWeatherPlan, ArchivedCookedWeatherRegion, ArchivedWeatherOverride, CookedWeatherPlan,
    CookedWeatherRegion, WeatherChoice, WeatherOverride, WeatherRegion, WeatherSlot, ZoneWeatherPlan,
};
pub use wind_volumes::{
    ArchivedCookedWindVolume, ArchivedWindKind, CookedWindVolume, MAX_WIND_VOLUMES, MIN_WIND_RADIUS,
    WindKind, ZoneWindVolume,
};

/// The pack a zone's own assets go in, from the zone source's file stem (`town.zone.ron` →
/// `zone_town`): the packer writes it and whoever loads the zone mounts it.
#[must_use]
pub fn pack_name(stem: &str) -> String {
    format!("zone_{stem}")
}
