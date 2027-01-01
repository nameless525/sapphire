//! Zones (M3 W1, spec §5.21): `.zone.ron` cooked to `.szone`, and a mesh per cell.
//!
//! The document and the cooked format are `sapphire_zone`'s, a plain-data crate the runtime reads too,
//! which is what keeps renderers, worlds and physics out of the cooker (#74's lesson). This module
//! places them in the cook: a source with a sidecar like any asset (`importer: Zone(())`), found by its
//! suffix, with no list anywhere of what zones there are.
//!
//! # Prefabs
//!
//! **A prefab is an assembly**, named by its sidecar's ID: kit pieces and shapes, placed and given
//! slots, with materials bound to those slots by its sidecar. That's the whole of the design: an
//! `.assembly.ron` already is a reusable arrangement of pieces with material slots, and a single kit
//! piece is a one-line assembly. A sidecar saying `cook: false` keeps it from cooking a mesh of its own
//! while a zone can still place it. A placement can override the transform and swap materials by slot
//! name. All of it is resolved here, so nothing about prefabs reaches the runtime: a cell's mesh names
//! final materials, and a zone names only final meshes. Any other importer as a prefab is refused.
//!
//! # Cells
//!
//! Culling is per instance by bounding sphere, and an instance is only as fine as its mesh, so the cook
//! merges each cell's geometry into one mesh, a sub-asset of the zone (`town.cell.2.-1.smesh`), in the
//! zone's space. Whole pieces go to cells and triangles are never cut: a piece belongs to the cell its
//! anchor falls in ([`sapphire_zone::grid`]), and a piece reaching more than a cell past its square
//! fails the cook, naming the placement, as one for the backdrop or for `split`. A placement with `split`
//! makes a piece of each of its assembly's own top-level placements, so one whole town document goes
//! in with one line.
//!
//! Each material used is a submesh, however many prefabs use it: draws are per material, and the
//! material a slot is bound to is what decides. Positions default to `Float32`, so pieces abutting
//! across a cell's edge meet exactly, as quantizing each across its own bounds wouldn't have them (the
//! town's sidecar says the same).
//!
//! # Levels of detail
//!
//! A zone's sidecar asks for its cells' levels (`lods`, the mesh cook's [`LodSettings`], measured as
//! every mesh's are: meters of error, the shading normals' folded in, relative to the cell's extent),
//! and by default asks for none, so a zone that doesn't ask cooks the bytes it always did: the town, the
//! ward, the hub and the proving ground keep one level (their cells are small and near). The benchmark's
//! district asks (M5 D6). A cell is a static instance like any other, so a renderer chooses its level by
//! that error projected to pixels, as it does an instance's.
//!
//! Each level simplifies the last one material by material ([`crate::optimize`]), and a material whose
//! triangles all go drops out of that level's submeshes. What a level may not move, so that no crack
//! opens between two cells at any two levels, or between a cell and what stands on it:
//!
//! - **The mesh's open border,** always (meshoptimizer's `LockBorder`, whatever the sidecar says): a
//!   cell's ground ends at its square's edge, where the next cell's begins, and a piece's own open
//!   edge (an awning, a sign, a wall with no foot) stays where it was.
//! - **Every vertex on a line of the grid** (within [`GRID_LINE_TOLERANCE`]), whichever cell's line it
//!   is: closed pieces abutting across a cell's edge (a wall cut where the cells meet) keep their end
//!   faces where the neighbour's are. It needs nothing of the neighbour, so each cell still cooks alone,
//!   and every line rather than the cell's own four, since a piece may reach a cell past its square.
//! - **Material seams and hard edges,** as in any mesh: a vertex two submeshes share is locked, and
//!   one where normals or texture coordinates split collapses only along the split, so a piece's foot
//!   (a hard edge against its base) slides along its own outline and never lifts off a floor.
//!
//! So a cell's border at every level is its level 0's, vertex for vertex and edge for edge, and two
//! cells at any two levels meet as they do at level 0. A flat floor simplifies within its plane, so
//! what stands on it stays on it; on uneven ground, what stands on it stays within the level's error
//! of it, which is under the allowance wherever that level draws. Instances aren't in a cell's mesh and
//! stand on its surfaces, never on its vertices. The zone's simulation half reads none of it: the
//! `.szone`, its colliders and its navmesh are the same bytes with levels or without.
//!
//! # Far cells' proxies
//!
//! A zone's sidecar may ask for its cells' proxies (`proxies`, M6 J7b, a chain of the mesh cook's levels):
//! for each cell with a merged mesh or an instance, one more mesh, `town.proxy.2.-1.smesh`, of the cell's
//! pieces merged as its mesh's are and each of its instances' assemblies placed where the zone stands it,
//! bound by the assembly's sidecar, all in the zone's space. **One draw:** every proxy draws one submesh in
//! the zone's one proxy material, each vertex reading its own material's colour and mask from the material's
//! palettes ([`proxy`]). **A coarse chain:** each material's triangles simplify down the chain on their own
//! (so no triangle mixes two materials' tiles) by meshoptimizer's sloppy simplifier, which clusters vertices
//! on a grid by position, with only the grid's lines locked, so the ground meets a neighbouring cell's
//! (`optimize::optimize_far`; its private `far_chain` says why not the mesh cook's edge collapses); the
//! proxy keeps the chain's levels and not the full detail, so a renderer chooses among them by distance as
//! it does any mesh's, and the finest it can draw is the chain's first. The cooked zone names each cell's
//! ([`sapphire_zone::ZonePresentation::proxies`]), which a renderer draws in the cell's place past its far
//! line. An instance whose mesh isn't an assembly of the tree is
//! refused, since there is nothing to merge. **Within the budget:** the zone's proxies together hold at most
//! [`PROXY_SHARE`] of the cook's meshes pool (`AssetBudgets`), since a far cell's proxy is resident with it,
//! or the zone's cook is refused with the numbers. A proxy's key holds its cell's recipe, where its
//! instances stand, the material each slot of their assemblies is bound to, the palette's materials, and its
//! prefabs' documents; a zone whose sidecar doesn't ask cooks what it did but for the cooked version (22).
//!
//! # Keys
//!
//! A cell's key holds what's in that cell, not the document: [`ZonePlan::recipe`] hashes its
//! pieces' prefabs, transforms and final materials, and its dependencies are its prefabs' documents
//! and what those read. So a save to one placement, or to a piece only some cells place, recooks those
//! cells and the zone's own `.szone`, whose key holds its cells' keys. Each cell then re-encodes for its
//! pack alone.
//!
//! The grain stops at prefabs: a save to a split prefab recooks every cell it reaches. A piece's own
//! file doesn't tell which of a prefab's entries place it, short of asking what the document's groups
//! nest, so this is the simple thing, and a cook that takes seconds at worst.
//!
//! # What a cook checks that a document can't
//!
//! On every cook, cached or not, since what's named can change while the zone stays the same: each
//! material, colliders, probe and encounter reference is that kind of asset of this tree, each instance's
//! a static mesh, and each encounter names this zone's own triggers and spawners.
//!
//! # Navigation
//!
//! A document with `navigation` makes a `.snav` of its own, a sub-asset (`town.snav`), baked from the
//! cooked `.scol` the zone names and its terrain's squares (M6 W12c, [`terrain`]'s "The navigation bake"),
//! either of which is enough, with the tile bounds and seeds the document gives. Its key holds that
//! section, its spawners' and checkpoints' places, what its spawners patrol, the colliders' key and what the
//! bake reads of its terrain, and nothing else: a save to a kit piece, a placement, a light or a tile's tint
//! leaves it alone, and a moved collider or an edited square rebakes the tiles it reaches ([`crate::nav`]).
//! Spawners and checkpoints seed it, so the cook refuses one that stands off it. The zone's `.szone` holds its
//! ID and its key.
//!
//! A bake holds each patrol to what it made: every point is on the mesh, with a way to it from the one
//! before, or the cook fails by that point's field. They aren't seeds, so a patrol can't make a roof real.
//!
//! # Reflection probes
//!
//! A document with `reflections` makes a `.sreflect` of its own, a sub-asset (`town.sreflect`), baked on the
//! probe grid's tracer from the zone's cooked cells, backdrop and instances under its day
//! ([`crate::reflections`]). Its key holds the probes, where the instances stand, those meshes' and their
//! materials' keys and the day's keys, so a save to a light or a spawner leaves it alone. The zone's `.szone`
//! names its ID, which its pack then holds.
//!
//! # Ambient characters
//!
//! A document with `ambient` (M5 C10, `sapphire_zone::ambient`) makes a `.sambient` of its own, a sub-asset
//! (`town.sambient`) beside its cells, which the zone's `.szone` doesn't name and whose ID the stage derives
//! from the zone's: so a zone without the section cooks to the bytes it always did, and its pack differs
//! only by that one asset. Its key holds the section and nothing else. A cook holds its cast's meshes and its
//! graph to their kinds when this tree has them; the benchmark's district names the shipped content's, which
//! its tree hasn't, as its walk mounts both (`bench`).
//!
//! # Exits
//!
//! An exit names another zone and a spawner in it, and a cook holds the two together from the other's
//! document, since each of two zones that lead to each other can't wait for the other's output. All the other
//! gives this one's `.szone` is its pack's name, from its source's stem, so that's in the key. Nothing of the
//! other is a reference, so it goes in no pack of this one's.
//!
//! # Shapes
//!
//! An editor moves one placement while the cells hold it merged, so an editor's cook (`CookOptions::editor`,
//! `cargo xtask content --cook editor`) also makes a mesh of each **shape** a zone places (M3 E5): a prefab,
//! with the materials a placement swaps and the axes its scale mirrors, in the prefab's own space
//! ([`sapphire_zone::Placement::shape_name`]). An editor draws each placement as its shape's mesh at the
//! rest of its transform, and a drag moves an instance with no cook. A shape's mesh cooks as a cell's does,
//! and its key holds its prefab, final materials and mirror, so a moved placement recooks only its cell.
//! Nothing names them and a game loads none, so a cook for an app makes none, and its packs are the bytes
//! they'd be without them; in an editor's, the packer puts them in the zone's pack with it. A zone with a
//! `split` placement has none: its prefab is a whole town.
//!
//! # Colliders
//!
//! A prefab carries no colliders: `colliders` is one set the zone names, as `PhysicsWorld::from_cooked`
//! takes, written apart from what's drawn. A placement or an instance names the colliders that stand for
//! it, and the `.szone`'s cook holds the two together ([`claims`]), so its key holds the colliders' too
//! whenever something names one. Its `surfaces` name colliders too (M6 A6), each of which the cook finds in the set
//! ([`claims::surfaces`]), and none of its grapple anchors may be inside one (M6 A18, [`claims::anchors`]).
//!
//! # Props
//!
//! A document with `props` (M7 D3b) names a kind's document for each, `<name>.prop.ron`, a path from its own directory
//! as its `day` is ([`props::kinds`]). The kinds have no sidecar and cook to nothing of their own: the `.szone` holds
//! each prop whole, so its key holds each kind's bytes and each kind's mesh, and the zone's cook holds a kind's shape
//! to that mesh and each prop to the scenery it stands on ([`props::check`]).
//!
//! # Foliage
//!
//! A document with `foliage` (M6 G1a) names a foliage document's sidecar ID, which the plan reads and checks
//! before anything cooks, and makes a `.sscatter` for each cell the foliage's layers reach, a sub-asset of the
//! zone (`grove.scatter.2.-1.sscatter`), its plants on the zone's colliders and its terrain, if it has one (M6
//! G2b) ([`scatter`]), kept off what of the zone its rules say (its splines, its placements' and its mesh
//! instances' footprints, its water: [`ZonePlan::cook_scatter`]). The `.szone` names the document and the
//! sets outside its digest, and holds in its key the document's ID and the cells it plans. A zone without it
//! cooks as it did but for the cooked version and an empty `foliage`, and keeps its digest.
//!
//! # Shelter
//!
//! A document whose weather plan may show a state that lets rain or snow fall, or that asks for shelter (M6 W6),
//! makes a `.sshelter` for each cell its `.szone` lists and each a mesh of theirs reaches, a sub-asset of the zone
//! (`town.shelter.2.-1.sshelter`): the heights of the highest faces it draws at the cook's texel, its merged meshes'
//! and its instances' ([`shelter`]). The plan reads the weather's states before anything cooks
//! ([`ZonePlan::plan_shelter`]), and once the meshes have cooked their bounds say which cells they reach
//! ([`ZonePlan::settle_shelter`]); the `.szone` names the tiles outside its digest. A zone without such weather cooks
//! none, and keeps its bytes but for the cooked version.
//!
//! # Water
//!
//! Each lake and river in a document's `water` (M6 W3a) makes a `.swater`, a sub-asset of the zone
//! (`town.water.<body ID>.swater`): its drawn mesh and its info texture, the bed on the zone's colliders when it
//! names any ([`water`]). Its key holds the body's shape and margin, the sizes the zone's water gives it, the
//! colliders' triangulation ([`crate::nav::TRIANGULATION`]) and the colliders' key, so a moved placement recooks none. Each that names no reflection probe has one placed for
//! it, baked with the document's ([`sapphire_zone::WaterBody::placed_probe`]). The `.szone` names each surface's
//! mesh outside its digest; a zone without water cooks as it did but for the cooked version
//! (`sapphire_zone::Zone::VERSION`, 17).
//!
//! Each river is also read along its own points (M6 H3a, [`river`]): its stretches' current and slope, its falls
//! and its effect sites, its rapids on the zone's colliders when it names any, into the `.szone`'s presentation
//! outside its digest. Such a zone's `.szone` holds the colliders' key and the reading's version
//! ([`river::RIVER_READING`]) in its own.
//!
//! A foliage document whose rules place a tree with a trunk (M6 G1b) also makes the zone's own collider set,
//! `grove.trunks.scol`, its colliders with every trunk joined ([`trunks`]), which the `.szone`'s simulation half
//! names in place of the document's `colliders`, and which the navmesh bakes from. Only such a zone moves its
//! digest.
//!
//! # Terrain
//!
//! A document with `terrain` (M6 W12a) names a terrain document's sidecar ID, which the plan reads and checks
//! before anything cooks, with its layer table and a tile a cell ([`terrain`]). Each cell makes a `.sterrain`, a
//! sub-asset of the zone (`hills.terrain.2.-1.sterrain`), its tile at the cook's spacing (1 m on the desktop, 2 m
//! on a phone). The `.szone`'s simulation half holds every cell's heights whole and its holes, the same on every
//! cook and in its digest, and its presentation names the layer table and each cell's tile outside it. Its key
//! holds the terrain document, the table and every tile; a tile's holds its own bytes, the range and the table.
//! A zone without it cooks as it did but for the cooked version, and keeps its digest.
//!
//! # Atmosphere volumes
//!
//! A document's `volumes` (M6 V1) each name a look by its path, as `day` does: the cook reads each look once,
//! checks it reads as a day, whole or partial ([`volume_looks`]), and holds its text in the `.szone`'s
//! presentation, and the `.szone`'s key holds each look's bytes, so a save to a biome preset recooks every zone
//! naming it. A zone without volumes cooks as it did but for the cooked version (`sapphire_zone::Zone::VERSION`,
//! 13) and an empty `atmosphere`, and keeps its digest.
//!
//! # Wind volumes
//!
//! A document's `wind_volumes` (M6 Y1b) are plain numbers the document's check refuses by field (a box or an
//! ellipsoid, a radius under the wind field's least, a falloff outside 0 to 1, a vortex that blows nothing, a
//! ninth), which the cook writes into the `.szone`'s presentation by ascending ID: no file is read and no key moves.
//! A zone without them cooks as it did but for the cooked version (17), and keeps its digest.
//!
//! # Placed effects
//!
//! A document's `effects` (M6 N9) are plain values the document's check refuses by field, which the cook writes into
//! the `.szone`'s presentation by place, backdrop first: an effect is named in the world's library, never referenced,
//! so no file is read and nothing becomes a dependency. A zone without them cooks as it did but for the cooked
//! version (21), and keeps its digest.
//!
//! # Fog volumes
//!
//! A document's `fog_volumes` (M6 V2) are plain values the document's check refuses by field (a bad shape, a
//! density past 1 per metre, a colour past 16, a falloff past 10, an edge negative or wider than its shape's least
//! extent, a 65th), which the cook writes into the `.szone`'s presentation by ascending ID: no file is read and no
//! key moves. A zone without them cooks as it did but for the cooked version (24), and keeps its digest.
//!
//! # The look rule
//!
//! A day off the one look every zone holds (M6 W23: its far fog by day, its shadow tints) cooks, and warns on every
//! cook of its zone ([`look_rule`]).
//!
//! # What it doesn't do
//!
//! The coplanar check runs within an assembly and not between placements, so two prefabs fighting in
//! one plane aren't refused yet.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::str::Utf8Error;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use glam::{Mat3, Mat4, Quat, Vec3};
use sapphire_assets::mesh::{Lod, PositionFormat, Submesh, Vertex, VertexFlags};
use sapphire_assets::{AssetBudgets, AssetId, AssetKind};
use sapphire_math::det;
use sapphire_nav::{NavGraph, PathSearch, Reach, RouteEnd};
use sapphire_navmesh::NavMesh;
use sapphire_serialize::postcard;
use sapphire_tod::TodTimeline;
use sapphire_tod::weather::{WeatherDocument, WeatherSchedule};
use sapphire_zone::foliage::{Avoid, Footprint, StrokeTile, Surroundings, scatter_part};
use sapphire_zone::grid::{CellCoord, Grid};
use sapphire_zone::terrain::CookedTerrainField;
use sapphire_zone::weather::ZoneWeatherPlan;
use sapphire_zone::{
    Bounds, CookedScatterCell, CookedZoneFoliage, FoliageDocument, Place, Zone, ZoneDocument, ZoneError,
    ZoneGeometry, ZoneLayer,
};
use serde::{Deserialize, Serialize};

use crate::assembly::{self, Assembly, AssemblyError, Detail, matches_pattern};
use crate::bake::OutlineSettings;
use crate::cache::{Cache, CacheError, CacheKey, Stage};
use crate::character_maps;
use crate::cook::Cook;
use crate::foliage;
use crate::mesh::{ImportedMaterial, ImportedMesh};
use crate::meta::{ImportSettings, SourceAsset};
use crate::nav::{self, BakeSettings, NavBakeError, Seed};
use crate::optimize::{self, LodSettings};
use crate::probes::bake::BakeScene;
use crate::sources::Sources;

pub mod claims;
pub mod faces;
#[cfg(test)]
mod levels_tests;
pub mod look_rule;
pub mod props;
pub mod proxy;
pub mod river;
pub mod scatter;
pub mod shelter;
pub mod terrain;
pub mod trunks;
pub mod water;

/// Reads and checks the document, its prefabs' too. Bump the version whenever that changes output for
/// the same document.
pub const IMPORTER: Stage = Stage { name: "zone document", version: 2 };

/// The `.szone` writer. Bump the version whenever it changes output for the same document and cells.
/// 2: M6 H2, the sea names its coast's `.swater`.
/// 3: floater bounds include tilt about the instance anchor.
/// 4: check grapple anchors against the simulation colliders.
/// 5: refuse weather hours that round to one moment, a transition given twice, and a wind too fast to place.
/// 6: M7 D3b, a zone's props, held to its geometry.
pub const COOKER: Stage = Stage { name: "szone", version: 6 };

/// What merges a cell's placed prefabs into one mesh and simplifies its levels: carries the assembly
/// importer's version, as that makes the triangles. Bump the top whenever merging or a cell's levels
/// change output for the same pieces (2: a cell's levels lock its border and the grid's lines, M5 D6).
pub const CELL_IMPORTER: Stage = Stage { name: "zone cell", version: (3 << 28) | assembly::IMPORTER.version };
// As `proxy::PROXY_IMPORTER`'s: past 15 the top bits would fall off.
const _: () = assert!(CELL_IMPORTER.version >> 28 == 3 && assembly::IMPORTER.version < 1 << 28);

/// How near a line of the grid a vertex of a cell's mesh is locked at every level, in metres: well
/// above a coordinate's rounding at the district's scale, and well below a piece's own detail.
pub const GRID_LINE_TOLERANCE: f32 = 1e-3;

/// What a zone source's file name ends with.
pub const SOURCE_SUFFIX: &str = ".zone.ron";

/// The document type a zone's `rigs` must be. The library's reader is `sapphire_world`'s, which the
/// cooker can't link (its presets resolve through the renderer's types), so a cook checks the type alone:
/// `sapphire_stage`'s `zone_looks` test reads every shipped zone's rigs with the runtime's reader, and a
/// zone whose rigs don't read can't be tripped into or opened.
const RIG_LIBRARY: &str = "sapphire::world::LightRigLibrary";

/// The document type a zone's `sky` must be: a sky material, not one of another family's.
const SKY_MATERIAL: &str = "sapphire::render::SkyMaterial";

/// Import settings for zones: how their cells' meshes cook. A source's own `MeshSettings` don't apply,
/// as a prefab's triangles join a cell's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZoneSettings {
    pub outline: OutlineSettings,
    /// Each cell's levels of detail: none by default. A cell's levels always lock its open border,
    /// whatever `lock_border` says (see the [module docs](self#levels-of-detail)).
    pub lods: LodSettings,
    pub position_format: PositionFormat,
    /// Each cell's proxy (M6 J7b, see the [module docs](self#far-cells-proxies)): none by default. Given, each
    /// cell cooks one more mesh, its merged mesh and its instances' assemblies in the zone's space, simplified
    /// down this chain, whose levels it keeps and not the full detail: its finest is the chain's first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxies: Option<LodSettings>,
}

impl Default for ZoneSettings {
    fn default() -> Self {
        Self {
            outline: OutlineSettings::default(),
            lods: LodSettings::new(Vec::new(), 0).expect("an empty chain is valid"),
            position_format: PositionFormat::Float32,
            proxies: None,
        }
    }
}

/// The share of a cook's meshes pool a zone's proxies may hold together (M6 J7b, the
/// [module docs](self#far-cells-proxies)): 48 MiB of the desktops' 384, 24 of the phones' 192.
pub const PROXY_SHARE: u64 = 8;

/// Why a zone's `count` proxies of `bytes` together don't fit the `cook`'s share of its meshes pool
/// ([`PROXY_SHARE`] of `AssetBudgets`'), with the numbers; `None` if they fit.
pub fn proxies_over_budget(count: usize, bytes: u64, cook: Cook) -> Option<String> {
    let budgets = match cook {
        Cook::Desktop => AssetBudgets::DESKTOP,
        Cook::Mobile => AssetBudgets::MOBILE,
    };
    let limit = budgets.resident[AssetKind::Mesh.index()] / PROXY_SHARE;
    const MIB: f64 = 1024.0 * 1024.0;
    (bytes > limit).then(|| {
        format!(
            "its {count} proxies hold {:.1} MiB, past the {:.1} MiB a zone's proxies may (1/{PROXY_SHARE} of the \
             {cook:?} cook's meshes pool): ask for a coarser chain",
            bytes as f64 / MIB,
            limit as f64 / MIB,
        )
    })
}

/// Builds a cell's proxy from its merged `mesh` (M6 J7b, [`ZonePlan::merge_proxy`]'s, a submesh a material):
/// each material's triangles simplified down `chain` alone with the grid's lines locked
/// ([`optimize::optimize_far`]), keeping the chain's levels and not the full detail; then every level's submeshes
/// folded into one, in the proxy material's slot ([`proxy::SLOT`]).
pub fn optimize_proxy(
    mesh: &mut ImportedMesh,
    chain: &LodSettings,
    settings: &ZoneSettings,
    grid: Grid,
    cook: Cook,
) {
    let pinned = grid_line_pins(mesh, grid);
    optimize::optimize_far(mesh, chain, settings.outline.weld_tolerance(), &pinned, cook);
    for lod in &mut mesh.lods {
        let first_index = lod.submeshes.first().map_or(0, |submesh| submesh.first_index);
        let index_count = lod.submeshes.iter().map(|submesh| submesh.index_count).sum();
        debug_assert!(
            lod.submeshes
                .windows(2)
                .all(|pair| pair[0].first_index + pair[0].index_count == pair[1].first_index),
            "a level's submeshes lie end to end"
        );
        lod.submeshes = vec![Submesh { first_index, index_count, material: 0 }];
    }
    mesh.materials = vec![ImportedMaterial { name: proxy::SLOT.to_owned(), generated: Default::default() }];
}

/// Builds the levels of a place's merged and baked `mesh` by `settings`, and orders it for the GPU, as
/// the mesh cook's [`crate::optimize`] does any mesh's, with its open border locked and, given its zone's
/// `grid` (a cell's, not the backdrop's or a shape's), every vertex on the grid's lines too (see the
/// [module docs](self#levels-of-detail)).
pub fn optimize_place(mesh: &mut ImportedMesh, settings: &ZoneSettings, grid: Option<Grid>, cook: Cook) {
    let lods = settings.lods.clone().lock_border(true);
    let pinned = match grid {
        Some(grid) if !lods.levels().is_empty() => grid_line_pins(mesh, grid),
        _ => Vec::new(),
    };
    optimize::optimize_pinned(mesh, &lods, settings.outline.weld_tolerance(), &pinned, cook);
}

/// Per vertex of `mesh`, whether it lies on a line of `grid`: within [`GRID_LINE_TOLERANCE`] of a
/// multiple of its cell's side in X or in Z.
pub fn grid_line_pins(mesh: &ImportedMesh, grid: Grid) -> Vec<bool> {
    let on_line = |value: f32| {
        let line = (value / grid.cell_size).round() * grid.cell_size;
        (value - line).abs() <= GRID_LINE_TOLERANCE
    };
    mesh.vertices.iter().map(|vertex| on_line(vertex.position[0]) || on_line(vertex.position[2])).collect()
}

/// A zone document that can't cook.
#[derive(Debug, thiserror::Error)]
pub enum ZoneCookError {
    #[error("the document isn't UTF-8")]
    Encoding(#[from] Utf8Error),
    #[error(transparent)]
    Zone(#[from] ZoneError),
    #[error("`{field}`: failed to place prefab {}", path.display())]
    Prefab {
        field: String,
        path: PathBuf,
        /// Boxed, as the cook's are: document and glTF errors are large.
        #[source]
        source: Box<AssemblyError>,
    },
    #[error("failed to read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Cache(#[from] CacheError),
    #[error("`navigation`: its bake failed")]
    Navigation(#[source] NavBakeError),
    /// The foliage document a zone names doesn't read, or a field of it is wrong: the error names it (M6 G1a).
    #[error("`foliage`: {}", path.display())]
    Foliage {
        path: PathBuf,
        #[source]
        source: ZoneError,
    },
    /// The terrain document or layer table a zone names doesn't read, a field of it is wrong, or its tiles' edges
    /// differ: the error names the field (M6 W12a).
    #[error("`terrain`: {}", path.display())]
    Terrain {
        path: PathBuf,
        #[source]
        source: ZoneError,
    },
    /// A tile of a zone's terrain doesn't read, or a sample of it is wrong (M6 W12a).
    #[error("`terrain.tiles ({}, {})`: {}", cell[0], cell[1], path.display())]
    Tile {
        path: PathBuf,
        cell: [i32; 2],
        #[source]
        source: sapphire_zone::terrain::TileError,
    },
    /// Spawners, checkpoints, seeds and patrol points the navmesh doesn't hold (M6 T11): every one the cook found,
    /// said as the first is.
    #[error(transparent)]
    Unplaced(Box<Unplaced>),
    /// What's wrong with an entry one of the zone's layers holds (M6 T8b), by the layer's own field
    /// ([`WholeZone::origin`]): a cook's refusal names the layer's file.
    #[error("in layer {named:?}")]
    Layer {
        /// As the zone names it.
        named: String,
        /// Its file.
        path: PathBuf,
        #[source]
        source: Box<ZoneCookError>,
    },
}

/// Every spawner, checkpoint, seed and patrol point a zone's navigation refuses in one cook (M6 T11), in the order
/// the cook looks (spawners, checkpoints, the zone's own seeds, then each patrol's points), never empty. It says
/// what its first says, and is caused by what caused that, so a cook that prints its error prints the first, as
/// it did when the first stopped the cook; the rest are for a tool that reads them ([`crate::refusal::Refusal`]).
#[derive(Debug)]
pub struct Unplaced {
    first: UnplacedPoint,
    rest: Vec<UnplacedPoint>,
}

impl Unplaced {
    /// A refusal of `points`, if there are any.
    fn refuse(points: Vec<UnplacedPoint>) -> Result<(), ZoneCookError> {
        let mut points = points.into_iter();
        match points.next() {
            Some(first) => Err(ZoneCookError::Unplaced(Box::new(Self { first, rest: points.collect() }))),
            None => Ok(()),
        }
    }

    /// The first point refused: what it says.
    #[must_use]
    pub const fn first(&self) -> &UnplacedPoint {
        &self.first
    }

    /// The others, in order.
    #[must_use]
    pub fn rest(&self) -> &[UnplacedPoint] {
        &self.rest
    }

    /// Every point, in order.
    pub fn iter(&self) -> impl Iterator<Item = &UnplacedPoint> {
        std::iter::once(&self.first).chain(&self.rest)
    }
}

/// One point of [`Unplaced`].
#[derive(Debug)]
pub struct UnplacedPoint {
    /// Its field, as a property path of the zone document: `spawners[2]`, `splines[0].points[3]`.
    pub field: String,
    /// Where the document puts it.
    pub position: [f32; 3],
    /// Why, as the cook says it.
    pub error: ZoneCookError,
}

impl std::fmt::Display for Unplaced {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.first.error, formatter)
    }
}

impl std::error::Error for Unplaced {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        std::error::Error::source(&self.first.error)
    }
}

impl ZoneCookError {
    pub(crate) fn invalid(field: impl Into<String>, problem: impl Into<String>) -> Self {
        Self::Zone(ZoneError::Invalid { field: field.into(), problem: problem.into() })
    }
}

/// Whether `path` names a zone source.
pub fn is_source(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(SOURCE_SUFFIX))
}

/// A zone source's file name without its suffix.
pub fn stem(relative: &Path) -> &str {
    crate::meta::source_stem(relative, SOURCE_SUFFIX)
}

/// The cooked file a zone source at `relative` writes: `town.zone.ron` → `town.szone`.
pub fn output_path(relative: &Path, extension: &str) -> PathBuf {
    relative.with_file_name(format!("{}.{extension}", stem(relative)))
}

/// What a place's mesh is called, among a zone's sub-assets. Never changed: its ID is derived from it.
pub fn part_name(place: Place) -> String {
    match place {
        Place::Backdrop => "backdrop".to_owned(),
        Place::Cell(cell) => format!("cell/{}/{}", cell.x, cell.z),
    }
}

/// The file a place's mesh cooks to: `town.zone.ron` → `town.cell.2.-1.smesh`, `town.backdrop.smesh`.
pub fn part_path(relative: &Path, place: Place, extension: &str) -> PathBuf {
    let stem = stem(relative);
    relative.with_file_name(match place {
        Place::Backdrop => format!("{stem}.backdrop.{extension}"),
        Place::Cell(cell) => format!("{stem}.cell.{}.{}.{extension}", cell.x, cell.z),
    })
}

/// The name of a cell's proxy (M6 J7b), which its ID is derived from.
pub fn proxy_name(cell: CellCoord) -> String {
    format!("proxy/{}/{}", cell.x, cell.z)
}

/// The file a cell's proxy cooks to (M6 J7b): `town.zone.ron` → `town.proxy.2.-1.smesh`.
pub fn proxy_path(relative: &Path, cell: CellCoord, extension: &str) -> PathBuf {
    relative.with_file_name(format!("{}.proxy.{}.{}.{extension}", stem(relative), cell.x, cell.z))
}

/// The file a shape's mesh cooks to: `proving_ground.zone.ron` → `proving_ground.prefab.0f3a….smesh`.
pub fn shape_path(relative: &Path, shape: &str, extension: &str) -> PathBuf {
    let stem = stem(relative);
    relative.with_file_name(format!("{stem}.{}.{extension}", shape.replace('/', ".")))
}

/// The file a zone's colliders with its trunks joined cook to (M6 G1b): `grove.zone.ron` → `grove.trunks.scol`.
pub fn trunks_path(relative: &Path, extension: &str) -> PathBuf {
    relative.with_file_name(format!("{}.trunks.{extension}", stem(relative)))
}

/// The file its far trees cook to (M6 W16c): `town.zone.ron` → `town.far.sscatter`.
pub fn far_trees_path(relative: &Path, extension: &str) -> PathBuf {
    relative.with_file_name(format!("{}.far.{extension}", stem(relative)))
}

/// The file a cell's shelter tile cooks to (M6 W6): `town.zone.ron` → `town.shelter.2.-1.sshelter`.
pub fn shelter_path(relative: &Path, cell: CellCoord, extension: &str) -> PathBuf {
    relative.with_file_name(format!("{}.shelter.{}.{}.{extension}", stem(relative), cell.x, cell.z))
}

/// The file a cell's scatter set cooks to (M6 G1a): `grove.zone.ron` → `grove.scatter.2.-1.sscatter`.
pub fn scatter_path(relative: &Path, cell: CellCoord, extension: &str) -> PathBuf {
    relative.with_file_name(format!("{}.scatter.{}.{}.{extension}", stem(relative), cell.x, cell.z))
}

/// The file a water body's drawn surface cooks to (M6 W3a), by its ID: `town.zone.ron` →
/// `town.water.0f3a1b2c3d4e5f60.swater`.
pub fn water_path(relative: &Path, body: u64, extension: &str) -> PathBuf {
    relative.with_file_name(format!("{}.water.{body:016x}.{extension}", stem(relative)))
}

/// What a navmesh's sub-asset is called among a zone's. Never changed: its ID is derived from it.
pub const NAVIGATION_PART: &str = "navigation";

/// What a zone's navmesh is, in place of the document (see the [module docs](self)). Spawners' and then
/// checkpoints' places are what seed it; their names, what a spawner spawns and a checkpoint's volume
/// don't matter. A zone with no checkpoints keys as it did before there were any.
#[derive(Serialize)]
struct NavigationRecipe<'a> {
    navigation: &'a sapphire_zone::ZoneNavigation,
    seeds: Vec<[f32; 3]>,
    /// What's held to the mesh, and whether its last point goes on to its first.
    patrols: Vec<(&'a [[f32; 3]], bool)>,
    settings: BakeSettings,
    /// What the bake reads of its terrain (M6 W12c, [`terrain::TerrainPlan::navigation_recipe`]): only a zone
    /// with terrain has it, so every other keys as it did before.
    #[serde(skip_serializing_if = "Option::is_none")]
    terrain: Option<[u8; 32]>,
}

/// What a zone's reflection probes' sub-asset is called among a zone's. Never changed: its ID is derived
/// from it.
pub const REFLECTIONS_PART: &str = "reflections";

/// The `.sambient` writer (M5 C10): a zone's ambient characters, an asset of its own. Bump the version
/// whenever it changes output for the same section.
pub const AMBIENT_COOKER: Stage = Stage { name: "sambient", version: 2 };

/// What keys a zone's reflection probes in place of the document (see [`ZonePlan::reflections_recipe`]).
#[derive(Serialize)]
struct ReflectionsRecipe<'a> {
    probes: &'a [sapphire_zone::ReflectionProbe],
    instances: Vec<InstanceRecipe>,
}

/// What an instance adds to the reflection probes' key: its mesh, place, turn, rotation and scale, written as
/// the tuple it was before `rotation` was when it has none, so a zone's probes key as they did.
#[derive(Serialize)]
struct InstanceRecipe {
    mesh: AssetId,
    at: [f32; 3],
    turn: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    rotation: Option<[f32; 3]>,
    scale: [f32; 3],
}

impl InstanceRecipe {
    fn of(instance: &sapphire_zone::document::Instance) -> Self {
        let (mesh, at, turn, rotation, scale) =
            (instance.mesh, instance.at, instance.turn, instance.rotation, instance.scale);
        Self { mesh, at, turn, rotation, scale }
    }
}

/// A prefab a zone places.
struct Prefab {
    path: PathBuf,
    /// What the document's bytes hashed to when the plan read them.
    hash: blake3::Hash,
    document_bytes: u64,
    assembly: Assembly,
    /// Its sidecar's materials, by slot.
    bindings: BTreeMap<String, AssetId>,
    /// The reads of the cook that planned it: its pieces', once a cell asks.
    files: Sources,
    /// What an import made of it, once a cell has asked: every cell that places it shares one import.
    geometry: Mutex<[Option<Arc<PrefabGeometry>>; 2]>,
}

/// A prefab's triangles, by which of its own top-level placements made them.
pub struct PrefabGeometry {
    vertices: Vec<Vertex>,
    slots: Vec<String>,
    /// For each top-level placement of the assembly, its triangles, by slot.
    parts: Vec<Vec<SlotTriangles>>,
}

/// A prefab part's triangles in one slot, as three indices each into [`PrefabGeometry::vertices`].
struct SlotTriangles {
    slot: usize,
    indices: Vec<u32>,
}

impl PrefabGeometry {
    fn new(mesh: ImportedMesh, owners: &[u32], parts: usize) -> Self {
        let mut by_part: Vec<BTreeMap<usize, Vec<u32>>> = vec![BTreeMap::new(); parts];
        for submesh in &mesh.lods[0].submeshes {
            let first = submesh.first_index as usize;
            let indices = &mesh.indices[first..first + submesh.index_count as usize];
            for (triangle, corners) in indices.as_chunks::<3>().0.iter().enumerate() {
                let owner = owners[first / 3 + triangle] as usize;
                by_part[owner].entry(submesh.material as usize).or_default().extend_from_slice(corners);
            }
        }
        Self {
            vertices: mesh.vertices,
            slots: mesh.materials.into_iter().map(|material| material.name).collect(),
            parts: by_part
                .into_iter()
                .map(|slots| {
                    slots.into_iter().map(|(slot, indices)| SlotTriangles { slot, indices }).collect()
                })
                .collect(),
        }
    }
}

/// One whole thing placed in a place.
#[derive(Clone, Copy, Debug)]
struct Piece {
    /// Its index in the document's `placements`.
    placement: usize,
    /// The assembly's top-level placement it is, if its placement is split.
    part: Option<usize>,
}

/// What a place holds of a zone's placed prefabs.
pub struct PlacePlan {
    pieces: Vec<Piece>,
    /// What keys its mesh in place of the document: a hash of its pieces (see the [module docs](self)).
    recipe: blake3::Hash,
}

/// What a piece adds to its place's recipe.
#[derive(Serialize)]
struct PieceRecipe<'a> {
    prefab: AssetId,
    part: Option<u32>,
    at: [f32; 3],
    turn: f32,
    /// Left out with none, so a zone that turns its placements keys its cells as it did before `rotation` was.
    #[serde(skip_serializing_if = "Option::is_none")]
    rotation: Option<[f32; 3]>,
    scale: [f32; 3],
    materials: &'a BTreeMap<String, AssetId>,
}

/// What a zone's document says about its cells, from before anything cooks: which parts it has, and
/// what keys each.
pub struct ZonePlan {
    /// The zone source's ID, which its parts' are derived from.
    id: AssetId,
    document: ZoneDocument,
    prefabs: BTreeMap<AssetId, Prefab>,
    /// Each placement's final materials, by its prefab's slot names.
    materials: Vec<BTreeMap<String, AssetId>>,
    places: BTreeMap<Place, PlacePlan>,
    /// Each shape's mesh, by [`sapphire_zone::Placement::shape_name`]: none if a placement is split.
    shapes: BTreeMap<String, ShapePlan>,
    /// The foliage document the zone names, if it names one (M6 G1a).
    foliage: Option<FoliagePlan>,
    /// Each ambience it and its volumes name, in [`ZoneDocument::named_ambience`]' order (M6 V9).
    ambience: Vec<AmbienceFile>,
    /// The ground its water's beds lie on, made by the first body that cooks (M6 W3a).
    water_ground: scatter::SharedGround,
    water_sizes: Mutex<HashMap<Cook, water::Sizing>>,
    /// Its terrain's field, which its water's beds lie on too (M6 W13a) and its plants stand on (M6 G2b), made by
    /// the first that asks.
    terrain_field: Mutex<Option<Arc<CookedTerrainField>>>,
    /// The terrain document the zone names, if it names one (M6 W12a).
    terrain: Option<terrain::TerrainPlan>,
    /// The cells that may have a shelter tile (M6 W6), by ascending `[x, z]`: none unless its weather may let rain or
    /// snow fall ([`Self::plan_shelter`]).
    shelter: Vec<CellCoord>,
    /// Those that have one, by ascending `[x, z]`, once its meshes have cooked ([`Self::settle_shelter`]).
    shelter_tiles: OnceLock<Vec<CellCoord>>,
    /// What its shelter tiles measure, read by the first that cooks.
    shelter_occluders: shelter::SharedOccluders,
    /// The hash of where its instances stand, which every shelter tile's key holds, made by the first that's keyed.
    shelter_instances: OnceLock<blake3::Hash>,
    /// Where the whole zone's entries came from, and each layer's bytes' hash when it was read (M6 T8b).
    origins: Origins,
    /// Whether its sidecar asks for its cells' proxies (M6 J7b, [`ZoneSettings::proxies`]).
    proxied: bool,
    /// The materials its proxies draw, ascending by ID ([`ZonePlan::proxy_palette`]), set by `with_proxies`.
    palette: Vec<AssetId>,
}

/// An ambience document a zone names, as the plan read it (M6 V9): its sidecar's ID, its file, its bytes' hash and
/// what it says.
struct AmbienceFile {
    id: AssetId,
    path: PathBuf,
    hash: blake3::Hash,
    ambience: sapphire_zone::Ambience,
}

/// What a zone's foliage document plans: a scatter set for each cell its layers reach ([`scatter`]).
struct FoliagePlan {
    /// Its sidecar's ID, which the zone names.
    id: AssetId,
    path: PathBuf,
    /// What the document's bytes hashed to when the plan read them.
    hash: blake3::Hash,
    /// What the document hashes to with its `strokes` cleared (M6 G7): what a set or the trunks read of it, so a
    /// stroke that names a new cell's tile recooks that cell alone, not every set.
    unstroked: blake3::Hash,
    document: FoliageDocument,
    cells: Vec<CellCoord>,
    /// Whether a rule places a tree with a trunk, so the zone joins trunks to its colliders ([`trunks`]).
    trunks: bool,
    /// Whether a kind has an impostor atlas, so the zone gathers its far trees from its sets (M6 W16c).
    far: bool,
    /// What of the zone its rules keep off, as the scatter sets' keys hold it ([`ScatterRecipe::around`]).
    around: blake3::Hash,
    /// The ground the sets stand on, made by the first that cooks.
    ground: scatter::SharedGround,
    /// What of the zone the sets keep off, made by the first that cooks.
    surroundings: Mutex<Option<Arc<Surroundings>>>,
    /// Each cell's tile of strokes it names (M6 G7), as the plan read and checked it.
    strokes: BTreeMap<CellCoord, StrokeFile>,
}

/// A tile of foliage strokes the plan read (M6 G7): its sidecar's ID, its file, and its bytes and their hash.
struct StrokeFile {
    id: AssetId,
    path: PathBuf,
    bytes: Vec<u8>,
    hash: blake3::Hash,
}

/// What keys a cell's scatter set in place of the zone's document (see [`scatter`]).
#[derive(Serialize)]
struct ScatterRecipe {
    cell: [i32; 2],
    cell_size: f32,
    /// [`nav::TRIANGULATION`]: the colliders' triangles are its ground.
    triangulation: u32,
    /// The assembly importer's version, when its rules keep off placements: each piece's box is its import's.
    assembly: Option<u32>,
    /// What of the zone its rules keep off: a hash of [`AroundRecipe`].
    around: [u8; 32],
    /// What its navmesh reads of its terrain, its heights and holes among it, if it has terrain (M6 G2b,
    /// [`terrain::TerrainPlan::navigation_recipe`]): the sets stand on it.
    terrain: Option<[u8; 32]>,
}

/// What of a zone a foliage document's rules keep off, for the scatter sets' keys: each only if a rule names it.
#[derive(Serialize)]
struct AroundRecipe<'a> {
    splines: Option<&'a [sapphire_zone::Spline]>,
    water: Vec<&'a sapphire_zone::water::WaterShape>,
    /// Each piece in a cell, as its cell's recipe has it.
    placements: Option<Vec<FootprintRecipe>>,
    /// Each mesh instance it keeps off (M6 G2c), as the reflection probes' key holds it, its mesh's bytes
    /// held by the sets' dependencies.
    instances: Option<Vec<InstanceRecipe>>,
}

/// What keys a zone's joined colliders and its `.szone` of its foliage, in place of the foliage document: the
/// document, its cells and whether it has trunks.
#[derive(Serialize)]
struct FoliageRecipe {
    id: AssetId,
    cells: Vec<[i32; 2]>,
    trunks: bool,
    /// Whether it gathers far trees (M6 W16c).
    far: bool,
}

/// What a piece in a cell adds to the scatter sets' keys when they keep off its footprint.
#[derive(Serialize)]
struct FootprintRecipe {
    prefab: AssetId,
    part: Option<u32>,
    at: [f32; 3],
    turn: f32,
    rotation: Option<[f32; 3]>,
    scale: [f32; 3],
}

/// What a zone's placements of one shape have in common: a mesh of the prefab alone, for an editor to draw
/// each with (M3 E5).
struct ShapePlan {
    /// The first placement of it, which stands for all of them.
    placement: usize,
    /// What keys its mesh in place of the document: its prefab, its final materials and its mirror.
    recipe: blake3::Hash,
}

/// What a shape adds to its mesh's recipe.
#[derive(Serialize)]
struct ShapeRecipe<'a> {
    prefab: AssetId,
    materials: &'a BTreeMap<String, AssetId>,
    mirror: [f32; 3],
}

/// Every assembly source of the tree by ID, whether it cooks a mesh of its own or not.
pub fn prefab_sources<'a>(sources: impl Iterator<Item = &'a SourceAsset>) -> HashMap<AssetId, SourceAsset> {
    sources
        .filter(|source| matches!(source.meta.importer, ImportSettings::Assembly(_)))
        .map(|source| (source.meta.id, source.clone()))
        .collect()
}

/// A placement's transform: `at · turn · scale`, or `at · rotation · scale`. Its orientation goes through
/// [`det`] ([`sapphire_zone::document::orientation`]), as a zone's instances' does, so a cell's content doesn't
/// hang on a platform's C math library.
fn placement_transform(at: [f32; 3], orientation: Quat, scale: [f32; 3]) -> Mat4 {
    Mat4::from_scale_rotation_translation(Vec3::from(scale), orientation, Vec3::from(at))
}

impl ZonePlan {
    /// Reads a zone document's prefabs and plans its parts, checking everything that takes no geometry and nothing
    /// that has cooked. `whole` is the zone with its layers ([`read_whole`]), a refusal of an entry a layer holds
    /// naming the layer ([`WholeZone::origin`]); `prefabs` is [`prefab_sources`]; `sources` is every source of the
    /// tree that cooks, by ID, which its `foliage` is found among. Files are read through `files` (M6 C11).
    pub fn new(
        id: AssetId,
        whole: WholeZone,
        prefabs: &HashMap<AssetId, SourceAsset>,
        sources: &HashMap<AssetId, SourceAsset>,
        files: &Sources,
    ) -> Result<Self, ZoneCookError> {
        let WholeZone { document, origins } = whole;
        let found = origins.clone();
        Self::plan(id, document, origins, prefabs, sources, files).map_err(|error| found.origin(error))
    }

    fn plan(
        id: AssetId,
        document: ZoneDocument,
        origins: Origins,
        prefabs: &HashMap<AssetId, SourceAsset>,
        sources: &HashMap<AssetId, SourceAsset>,
        files: &Sources,
    ) -> Result<Self, ZoneCookError> {
        let mut read = BTreeMap::new();
        let mut materials = Vec::with_capacity(document.placements.len());
        for (index, placement) in document.placements.iter().enumerate() {
            let field = format!("placements[{index}]");
            if let Entry::Vacant(entry) = read.entry(placement.prefab) {
                let source = prefabs.get(&placement.prefab).ok_or_else(|| {
                    let problem = format!("{} isn't an assembly of this content tree", placement.prefab);
                    ZoneCookError::invalid(format!("{field}.prefab"), problem)
                })?;
                entry.insert(Prefab::read(source, &field, files)?);
            }
            let prefab = &read[&placement.prefab];
            let mut resolved = prefab.bindings.clone();
            for (slot, id) in &placement.materials {
                if !prefab.has_slot(slot) {
                    let problem = format!("{} has no slot `{slot}`", prefab.path.display());
                    return Err(ZoneCookError::invalid(format!("{field}.materials"), problem));
                }
                resolved.insert(slot.clone(), *id);
            }
            materials.push(resolved);
        }
        // An instance is held to its colliders by what its assembly draws, as a placement is.
        for (index, instance) in document.instances.iter().enumerate() {
            if instance.colliders.is_empty() {
                continue;
            }
            if let Entry::Vacant(entry) = read.entry(instance.mesh) {
                let field = format!("instances[{index}]");
                let source = prefabs.get(&instance.mesh).ok_or_else(|| {
                    let problem = format!(
                        "{} isn't an assembly of this content tree, so nothing can hold colliders to what it \
                         draws",
                        instance.mesh
                    );
                    ZoneCookError::invalid(format!("{field}.colliders"), problem)
                })?;
                entry.insert(Prefab::read(source, &field, files)?);
            }
        }

        let mut pieces: BTreeMap<Place, Vec<Piece>> = BTreeMap::new();
        for (index, placement) in document.placements.iter().enumerate() {
            let Some(split) = &placement.split else {
                let place = document.place_of(placement.at, placement.backdrop);
                pieces.entry(place).or_default().push(Piece { placement: index, part: None });
                continue;
            };
            let field = format!("placements[{index}].split.backdrop");
            let assembly = &read[&placement.prefab].assembly;
            let transform = placement_transform(placement.at, placement.orientation(), placement.scale);
            let mut matched = vec![false; split.backdrop.len()];
            for (part, entry) in assembly.place.iter().enumerate() {
                let mut backdrop = false;
                for (pattern, matched) in split.backdrop.iter().zip(&mut matched) {
                    if matches_pattern(pattern, entry.name()) {
                        backdrop = true;
                        *matched = true;
                    }
                }
                let anchor = transform.transform_point3(Vec3::from(entry.at));
                let place = document.place_of(anchor.to_array(), backdrop);
                pieces.entry(place).or_default().push(Piece { placement: index, part: Some(part) });
            }
            // A stale pattern would drop a mountain into a cell without a word.
            if let Some(stale) = matched.iter().position(|matched| !matched) {
                let problem = format!("`{}` matches none of the prefab's placements", split.backdrop[stale]);
                return Err(ZoneCookError::invalid(field, problem));
            }
        }

        let places = pieces
            .into_iter()
            .map(|(place, pieces)| {
                let recipes: Vec<PieceRecipe<'_>> = pieces
                    .iter()
                    .map(|piece| {
                        let placement = &document.placements[piece.placement];
                        PieceRecipe {
                            prefab: placement.prefab,
                            part: piece.part.map(|part| part as u32),
                            at: placement.at,
                            turn: placement.turn,
                            rotation: placement.rotation,
                            scale: placement.scale,
                            materials: &materials[piece.placement],
                        }
                    })
                    .collect();
                // The simplifier pins vertices on grid lines for cells, never for the backdrop.
                let grid = matches!(place, Place::Cell(_)).then_some(document.grid.cell_size);
                let encoded =
                    postcard::to_allocvec(&(recipes, grid)).expect("a piece's recipe always encodes");
                (place, PlacePlan { pieces, recipe: blake3::hash(&encoded) })
            })
            .collect();
        let mut shapes = BTreeMap::new();
        if !document.has_split() {
            for (index, placement) in document.placements.iter().enumerate() {
                shapes.entry(placement.shape_name()).or_insert_with(|| {
                    let recipe = ShapeRecipe {
                        prefab: placement.prefab,
                        materials: &materials[index],
                        mirror: placement.mirror(),
                    };
                    let encoded = postcard::to_allocvec(&recipe).expect("a shape's recipe always encodes");
                    ShapePlan { placement: index, recipe: blake3::hash(&encoded) }
                });
            }
        }
        let mut plan = Self {
            id,
            document,
            prefabs: read,
            materials,
            places,
            shapes,
            foliage: None,
            ambience: Vec::new(),
            water_ground: scatter::SharedGround::default(),
            water_sizes: Mutex::default(),
            terrain_field: Mutex::new(None),
            terrain: None,
            shelter: Vec::new(),
            shelter_tiles: OnceLock::new(),
            shelter_occluders: shelter::SharedOccluders::default(),
            shelter_instances: OnceLock::new(),
            origins,
            proxied: false,
            palette: Vec::new(),
        };
        plan.ambience = (plan.document.named_ambience().into_iter())
            .map(|(field, id)| read_ambience(&field, id, sources, files))
            .collect::<Result<_, _>>()?;
        plan.terrain = plan
            .document
            .terrain
            .map(|id| terrain::TerrainPlan::read(id, &plan.document, sources, files))
            .transpose()?;
        // After the terrain: its foliage keeps off mesh instances but its tiles' stand-ins.
        plan.foliage =
            plan.document.foliage.map(|id| FoliagePlan::read(id, &plan, sources, files)).transpose()?;
        Ok(plan)
    }

    /// The zone source's ID.
    pub fn id(&self) -> AssetId {
        self.id
    }

    /// The ID of the zone's navmesh, which it has if its document says so.
    pub fn navigation_id(&self) -> Option<AssetId> {
        self.document.navigation.as_ref().map(|_| self.id.sub_asset(NAVIGATION_PART))
    }

    /// What the key of the zone's navmesh holds in place of the document's hash.
    pub fn navigation_recipe(&self) -> blake3::Hash {
        let navigation = self.document.navigation.as_ref().expect("only a document with `navigation` bakes");
        let recipe = NavigationRecipe {
            navigation,
            seeds: (self.document.spawners.iter().map(|spawner| spawner.position))
                .chain(self.document.checkpoints.iter().map(|checkpoint| checkpoint.position))
                .collect(),
            patrols: self.document.patrols().map(|(_, spline)| (&spline.points[..], spline.closed)).collect(),
            settings: BakeSettings::CHARACTER,
            terrain: self.terrain.as_ref().map(|terrain| *terrain.navigation_recipe().as_bytes()),
        };
        blake3::hash(&postcard::to_allocvec(&recipe).expect("a navigation recipe always encodes"))
    }

    /// The ID of the zone's reflection probes, which it has if its document places any (M5 L2), or the cook
    /// places one for its water (M6 W3a, [`ZoneDocument::reflection_probes`]).
    pub fn reflections_id(&self) -> Option<AssetId> {
        (!self.document.reflection_probes().is_empty()).then(|| self.id.sub_asset(REFLECTIONS_PART))
    }

    /// What the key of the zone's reflection probes holds in place of the document's hash: the probes, those
    /// placed for its water among them, and where the instances stand, the rest of what they see being their
    /// meshes' keys and the day's keys ([`crate::reflections`]).
    pub fn reflections_recipe(&self) -> blake3::Hash {
        let recipe = ReflectionsRecipe {
            probes: &self.document.reflection_probes(),
            instances: self.instance_recipes(),
        };
        blake3::hash(&postcard::to_allocvec(&recipe).expect("a reflections recipe always encodes"))
    }

    /// Where each of the document's instances stands, as the keys of what sees them hold it: the reflection
    /// probes' and the shelter tiles' (M6 W6).
    fn instance_recipes(&self) -> Vec<InstanceRecipe> {
        self.document.instances.iter().map(InstanceRecipe::of).collect()
    }

    /// The ID of the zone's ambient characters, which it has if its document has an `ambient` section (M5
    /// C10): `sapphire_zone::AMBIENT_PART`, which the stage finds by the zone's ID.
    pub fn ambient_id(&self) -> Option<AssetId> {
        self.document.ambient.is_some().then(|| self.id.sub_asset(sapphire_zone::AMBIENT_PART))
    }

    /// What the key of the zone's ambient characters holds in place of the document's hash: the section alone,
    /// so a save to anything else in the document leaves it alone, and its cook reads nothing else.
    pub fn ambient_recipe(&self) -> blake3::Hash {
        let section =
            serde_json::to_vec(&self.document.ambient).expect("a checked section's numbers are finite");
        blake3::hash(&section)
    }

    /// What the zone's `terrain` plans, if it names one (M6 W12a).
    pub fn terrain(&self) -> Option<&terrain::TerrainPlan> {
        self.terrain.as_ref()
    }

    /// The cells that have a tile of terrain, by ascending `[x, z]`: none unless the document names `terrain`.
    pub fn terrain_cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        self.terrain.iter().flat_map(terrain::TerrainPlan::cells)
    }

    /// The ID of a cell's tile of terrain.
    pub fn terrain_id(&self, cell: CellCoord) -> AssetId {
        terrain::tile_id(self.id, cell)
    }

    /// Plans a shelter tile for each cell its `.szone` lists and each a mesh of theirs may reach, if a state its
    /// weather plan names lets anything fall or lays a cover (frost, snow, sand or ice: M6 Z3, as the stage declares
    /// the cover by), or its document asks for them (`shelter`) (M6 W6, [`shelter`]), reading the plan's states from
    /// beside the zone at `zone`. The bench district, which names no weather, plans none.
    pub fn plan_shelter(&mut self, zone: &Path, files: &Sources) -> Result<(), ZoneCookError> {
        let falls = match self.document.weather_plan.as_ref() {
            Some(weather) => {
                let (_, bytes) = read_document(zone, "weather_plan.states", &weather.states, files)?;
                let text = weather_text(bytes, weather)?;
                let states = WeatherDocument::from_ron(&text).map_err(|error| {
                    ZoneCookError::invalid("weather_plan.states", format!("it doesn't read: {error}"))
                })?;
                (weather.names().into_iter()).any(|name| {
                    let state = states.state(name).map(|index| &states.states()[index]);
                    state.is_some_and(|state| state.lets_fall() || state.covers())
                })
            }
            None => false,
        };
        if !falls && !self.document.shelter {
            return Ok(());
        }
        shelter::check_grid(self.document.grid)?;
        let mut cells = self.sheltered_cells();
        cells.extend(self.cell_meshes().flat_map(|(cell, _, _)| shelter::about(cell)));
        self.shelter = cells.into_iter().collect();
        Ok(())
    }

    /// The cells its `.szone` lists for what its document places in them: those with a merged mesh, an instance, a
    /// light or an effect.
    fn sheltered_cells(&self) -> BTreeSet<CellCoord> {
        let document = &self.document;
        let points = (document.lights.iter().map(|light| (light.position, light.backdrop)))
            .chain(document.effects.iter().map(|placed| (placed.position, placed.backdrop)))
            .filter_map(|(at, backdrop)| cell_in(document.place_of(at, backdrop)));
        self.cell_meshes().map(|(cell, _, _)| cell).chain(points).collect()
    }

    /// Each mesh its cells place, not the backdrop's: the cell it stands in, its ID, and the instance it's placed as,
    /// if it isn't a merged mesh, whose vertices are in the zone's space already.
    fn cell_meshes(
        &self,
    ) -> impl Iterator<Item = (CellCoord, AssetId, Option<&sapphire_zone::Instance>)> + '_ {
        let merged =
            self.places().filter_map(move |place| Some((cell_in(place)?, self.part_id(place), None)));
        let instances = self.document.instances.iter().filter_map(move |instance| {
            let cell = cell_in(self.document.place_of(instance.at, instance.backdrop))?;
            Some((cell, instance.mesh, Some(instance)))
        });
        merged.chain(instances)
    }

    /// The cells that may have a shelter tile, by ascending `[x, z]` ([`Self::plan_shelter`]): a part is planned for
    /// each, and [`Self::settle_shelter`] says which cook.
    pub fn shelter_cells(&self) -> &[CellCoord] {
        &self.shelter
    }

    /// The cells that have a shelter tile on `cook`, by ascending `[x, z]`: those its `.szone` lists, and those a mesh
    /// of theirs reaches by the box `bounds` gives of it cooked ([`shelter::reached`]). Worked out by the first to
    /// ask, once its meshes have cooked.
    pub fn settle_shelter<E>(
        &self,
        cook: Cook,
        bounds: impl Fn(AssetId) -> Result<Bounds, E>,
    ) -> Result<&[CellCoord], E> {
        if let Some(cells) = self.shelter_tiles.get() {
            return Ok(cells);
        }
        let mut cells = BTreeSet::new();
        if !self.shelter.is_empty() {
            cells = self.sheltered_cells();
            for (cell, mesh, instance) in self.cell_meshes() {
                let mut around = bounds(mesh)?;
                if let Some(instance) = instance {
                    around = placed_bounds(around, instance.at, instance.orientation(), instance.scale);
                }
                cells.extend(shelter::reached(self.document.grid, cell, around, shelter::texel(cook)));
            }
        }
        Ok(self.shelter_tiles.get_or_init(|| cells.into_iter().collect()))
    }

    /// The cells [`Self::settle_shelter`] settled on.
    fn shelter_tiles(&self) -> &[CellCoord] {
        self.shelter_tiles.get().expect("a tile and the `.szone` are keyed by the settled cells first")
    }

    /// The ID of a cell's shelter tile.
    pub fn shelter_id(&self, cell: CellCoord) -> AssetId {
        self.id.sub_asset(&sapphire_zone::shelter::shelter_part(cell))
    }

    /// What the key of a cell's shelter tile holds in place of the document's hash on `cook` ([`shelter`]).
    pub fn shelter_recipe(&self, cell: CellCoord, cook: Cook) -> blake3::Hash {
        let instances = self.shelter_instances.get_or_init(|| {
            blake3::hash(&postcard::to_allocvec(&self.instance_recipes()).expect("instances always encode"))
        });
        shelter::recipe(self.document.grid, cell, cook, *instances.as_bytes())
    }

    /// What its shelter tiles measure, from the scene `read` reads for the first that cooks, its faces found by
    /// cell once ([`shelter`]).
    pub fn shelter_occluders<E>(
        &self,
        read: impl FnOnce() -> Result<BakeScene, E>,
    ) -> Result<Arc<shelter::Occluders>, E> {
        (self.shelter_occluders).of(|| {
            let grid = self.document.grid;
            read().map(|scene| shelter::Occluders::from_scene(&scene, grid, self.shelter_tiles()))
        })
    }

    /// Cooks a cell's shelter tile on `cook` over `occluders` ([`shelter`]).
    pub fn cook_shelter(
        &self,
        cell: CellCoord,
        cook: Cook,
        occluders: &shelter::Occluders,
    ) -> Result<Vec<u8>, ZoneCookError> {
        shelter::cook(occluders, self.document.grid, cell, cook)
    }

    /// What the `.szone` names of its shelter on `cook`: its texel and each cell's tile.
    fn cooked_shelter(&self, cook: Cook) -> Option<sapphire_zone::CookedZoneShelter> {
        (!self.shelter.is_empty()).then(|| sapphire_zone::CookedZoneShelter {
            texel: shelter::texel(cook),
            cells: (self.shelter_tiles().iter())
                .map(|&cell| sapphire_zone::CookedShelterCell {
                    coord: [cell.x, cell.z],
                    tile: self.shelter_id(cell),
                })
                .collect(),
        })
    }

    /// The cells that have a scatter set, by ascending `[x, z]`: none unless the document names `foliage`.
    pub fn scatter_cells(&self) -> &[CellCoord] {
        self.foliage.as_ref().map_or(&[], |foliage| &foliage.cells)
    }

    /// The ID of a cell's scatter set.
    pub fn scatter_id(&self, cell: CellCoord) -> AssetId {
        self.id.sub_asset(&scatter_part(cell))
    }

    /// What the key of a cell's scatter set holds in place of the document's hash: the cell and the grid, the
    /// triangles' version, and what of the zone its rules keep off, the foliage document, the colliders and the
    /// prefabs whose footprints it keeps off being its dependencies ([`scatter`]).
    pub fn scatter_recipe(&self, cell: CellCoord) -> blake3::Hash {
        let foliage = self.foliage.as_ref().expect("only a zone that names `foliage` plans scatter sets");
        let recipe = ScatterRecipe {
            cell: [cell.x, cell.z],
            cell_size: self.document.grid.cell_size,
            triangulation: nav::TRIANGULATION,
            assembly: self.scatter_reads_prefabs().then_some(assembly::IMPORTER.version),
            around: *foliage.around.as_bytes(),
            terrain: self.terrain.as_ref().map(|terrain| *terrain.navigation_recipe().as_bytes()),
        };
        blake3::hash(&postcard::to_allocvec(&recipe).expect("a scatter recipe always encodes"))
    }

    /// Every piece in a cell, in the order its footprint is measured ([`Self::footprints`]).
    fn cell_pieces(&self) -> Vec<FootprintRecipe> {
        let cells = self.places.iter().filter(|(place, _)| **place != Place::Backdrop);
        cells
            .flat_map(|(_, plan)| &plan.pieces)
            .map(|piece| {
                let placement = &self.document.placements[piece.placement];
                FootprintRecipe {
                    prefab: placement.prefab,
                    part: piece.part.map(|part| part as u32),
                    at: placement.at,
                    turn: placement.turn,
                    rotation: placement.rotation,
                    scale: placement.scale,
                }
            })
            .collect()
    }

    /// The mesh instances its scatter sets keep off when they keep off placements (M6 G2c), by index: every
    /// one but the backdrop's and those whose mesh stands in for a terrain tile, which is the ground the
    /// plants stand on.
    fn kept_instances(&self) -> impl Iterator<Item = (usize, &sapphire_zone::document::Instance)> {
        let stands_in = |mesh| self.terrain.as_ref().is_some_and(|terrain| terrain.stands_in(mesh));
        (self.document.instances.iter().enumerate())
            .filter(move |(_, instance)| !instance.backdrop && !stands_in(instance.mesh))
    }

    /// Each mesh its scatter sets keep off an instance of (M6 G2c), once, ascending: what they read the
    /// cooked bounds of. None unless they keep off placements.
    pub fn kept_meshes(&self) -> BTreeSet<AssetId> {
        if !self.scatter_reads_prefabs() {
            return BTreeSet::new();
        }
        self.kept_instances().map(|(_, instance)| instance.mesh).collect()
    }

    /// Whether its scatter sets keep off its placements' and its mesh instances' footprints, and so read its
    /// prefabs and its instances' cooked meshes ([`Self::kept_meshes`]).
    pub fn scatter_reads_prefabs(&self) -> bool {
        self.foliage.as_ref().is_some_and(|foliage| foliage.avoids_placements())
    }

    /// Every prefab a cell places, each once, for a key: what the footprints its scatter sets keep off are of.
    pub fn prefab_files(&self) -> Vec<(AssetId, &Path, blake3::Hash)> {
        let cells = self.places.keys().filter(|place| **place != Place::Backdrop);
        let ids: BTreeSet<AssetId> = cells
            .flat_map(|place| self.places[place].pieces.iter())
            .map(|piece| self.document.placements[piece.placement].prefab)
            .collect();
        ids.into_iter().map(|id| (id, self.prefabs[&id].path.as_path(), self.prefabs[&id].hash)).collect()
    }

    /// The ID of its trunks, its document's colliders with its trees' trunks joined, which it has if its foliage
    /// has a rule placing a kind with a trunk, whether or not one stands (M6 G1b, [`trunks`]). A zone without
    /// has none, colliders or not.
    pub fn trunks_id(&self) -> Option<AssetId> {
        self.foliage
            .as_ref()
            .is_some_and(|foliage| foliage.trunks)
            .then(|| self.id.sub_asset(trunks::TRUNKS_PART))
    }

    /// The ID of its far trees (M6 W16c, `sapphire_zone::foliage::ScatterSet::far_trees`), which it has if its
    /// foliage has a kind with an impostor atlas, whatever its sets place: none for a zone without.
    pub fn far_trees_id(&self) -> Option<AssetId> {
        let far = self.foliage.as_ref().is_some_and(|foliage| foliage.far);
        far.then(|| self.id.sub_asset(sapphire_zone::foliage::FAR_TREES_PART))
    }

    /// Gathers its far trees from its cooked scatter `sets` (M6 W16c): every plant of a kind with an impostor atlas,
    /// its bytes and its ID as its set has them. They never reach its colliders: each trunk is joined once, from its
    /// own cell's set ([`Self::cook_trunks`]).
    pub fn cook_far_trees(&self, sets: &[&[u8]]) -> Result<Vec<u8>, ZoneCookError> {
        let foliage = self.foliage.as_ref().expect("only a zone with impostor kinds gathers far trees");
        let kinds = &foliage.document.kinds;
        let impostor = |kind: u32| kinds.get(kind as usize).is_some_and(|kind| kind.impostor);
        let read: Vec<&sapphire_zone::ArchivedScatterSet> = (sets.iter())
            .map(|bytes| sapphire_zone::ScatterSet::read(bytes))
            .collect::<Result<_, _>>()
            .map_err(|error| foliage.error(error.into()))?;
        let far = sapphire_zone::ScatterSet::far_trees(read, impostor)
            .map_err(|error| foliage.error(error.into()))?;
        let cooked = far.to_cooked().map_err(|error| foliage.error(error.into()))?;
        sapphire_zone::ScatterSet::read(&cooked).map_err(|error| foliage.error(error.into()))?;
        Ok(cooked.into_vec())
    }

    /// What the key of its joined colliders, and of its `.szone`, holds of its foliage in place of the foliage
    /// document's bytes: the document, the cells it plans and whether it has trunks and far trees (M6 W16c). The sets'
    /// keys hold the rest.
    pub fn foliage_recipe(&self) -> Option<blake3::Hash> {
        let foliage = self.foliage.as_ref()?;
        let recipe = FoliageRecipe {
            id: foliage.id,
            cells: foliage.cells.iter().map(|cell| [cell.x, cell.z]).collect(),
            trunks: foliage.trunks,
            far: foliage.far,
        };
        Some(blake3::hash(&postcard::to_allocvec(&recipe).expect("a foliage recipe always encodes")))
    }

    /// Joins its trees' trunks, from its cooked scatter `sets`, to its document's cooked `colliders` ([`trunks`]).
    pub fn cook_trunks(&self, colliders: &[u8], sets: &[&[u8]]) -> Result<Vec<u8>, ZoneCookError> {
        let foliage = self.foliage.as_ref().expect("only a zone with trunks joins them");
        trunks::join(colliders, &foliage.document, sets).map_err(|error| foliage.error(error))
    }

    /// The tile of strokes a cell's scatter set reads (M6 G7), as the plan read it: its ID, its file and what its
    /// bytes hashed to.
    pub fn stroke_file(&self, cell: CellCoord) -> Option<(AssetId, &Path, blake3::Hash)> {
        let file = self.foliage.as_ref()?.strokes.get(&cell)?;
        Some((file.id, file.path.as_path(), file.hash))
    }

    /// Each ambience document the zone and its volumes name, as the plan read it (M6 V9): its ID, its file and what
    /// its bytes hashed to.
    pub fn ambience_files(&self) -> impl Iterator<Item = (AssetId, &Path, blake3::Hash)> {
        self.ambience.iter().map(|file| (file.id, file.path.as_path(), file.hash))
    }

    /// The foliage document the zone names, as the plan read it: its ID, its file and what its bytes hashed to.
    pub fn foliage_file(&self) -> Option<(AssetId, &Path, blake3::Hash)> {
        self.foliage.as_ref().map(|foliage| (foliage.id, foliage.path.as_path(), foliage.hash))
    }

    /// What the foliage document hashes to with its `strokes` cleared (M6 G7): what its sets and trunks key on, each
    /// set with its own cell's tile beside it.
    pub fn foliage_unstroked(&self) -> Option<blake3::Hash> {
        self.foliage.as_ref().map(|foliage| foliage.unstroked)
    }

    /// Cooks a cell's scatter set, standing on the zone's cooked `colliders` ([`scatter`]) and kept off what of
    /// the zone its rules say: its splines and its water from its document, its placements' footprints from
    /// each piece's box in its prefab's space, each turned and placed as its placement is, and its mesh
    /// instances' from the bounds `meshes` gives of each of [`Self::kept_meshes`] cooked (M6 G2c), or why it
    /// can't; beside its bytes, [`scatter::cook`]'s note of trees past what a sink byte holds (M6 W16d).
    pub fn cook_scatter(
        &self,
        cell: CellCoord,
        colliders: &[u8],
        meshes: &dyn Fn(AssetId) -> Result<Bounds, String>,
    ) -> Result<(Vec<u8>, Option<String>), ZoneCookError> {
        let foliage = self.foliage.as_ref().expect("only a zone that names `foliage` plans scatter sets");
        let ground = foliage.ground.of(colliders)?;
        let around = self.surroundings(foliage, meshes)?;
        let strokes = foliage.strokes.get(&cell).map(|file| StrokeTile::read(&file.bytes)).transpose();
        let strokes = strokes.expect("the plan read and checked every tile");
        let grid = self.document.grid;
        let cooked = match self.terrain_field()? {
            Some(field) => {
                let terrain = scatter::TerrainGround { colliders: &ground, field: &field };
                let sink = sapphire_zone::foliage::sink::TerrainSink::new(&field);
                scatter::cook(
                    &foliage.document,
                    &terrain,
                    sink.as_ref(),
                    &around,
                    grid,
                    cell,
                    strokes.as_ref(),
                )
            }
            None => scatter::cook(&foliage.document, &*ground, None, &around, grid, cell, strokes.as_ref()),
        };
        cooked.map_err(|error| foliage.error(error))
    }

    /// What of the zone its scatter sets keep off, made once.
    fn surroundings(
        &self,
        foliage: &FoliagePlan,
        meshes: &dyn Fn(AssetId) -> Result<Bounds, String>,
    ) -> Result<Arc<Surroundings>, ZoneCookError> {
        let mut kept = foliage.surroundings.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(around) = &*kept {
            return Ok(Arc::clone(around));
        }
        let footprints = if foliage.avoids_placements() { self.footprints(meshes)? } else { Vec::new() };
        let around = Arc::new(Surroundings::new(&self.document, footprints));
        *kept = Some(Arc::clone(&around));
        Ok(around)
    }

    /// Every piece's footprint in a cell, the backdrop's aside: the box round its triangles in its prefab's space
    /// at full detail, placed as its placement is. A split placement's pieces are each their own. Then each
    /// kept mesh instance's ([`Self::kept_instances`]): its cooked mesh's bounds, which `meshes` gives,
    /// placed as it is.
    fn footprints(
        &self,
        meshes: &dyn Fn(AssetId) -> Result<Bounds, String>,
    ) -> Result<Vec<Footprint>, ZoneCookError> {
        let mut footprints = Vec::new();
        for (place, plan) in &self.places {
            if *place == Place::Backdrop {
                continue;
            }
            for piece in &plan.pieces {
                let placement = &self.document.placements[piece.placement];
                let field = format!("placements[{}]", piece.placement);
                let read = &self.prefabs[&placement.prefab];
                let geometry = read.geometry(Detail::Full).map_err(|source| ZoneCookError::Prefab {
                    field,
                    path: read.path.clone(),
                    source: Box::new(source),
                })?;
                let parts = match piece.part {
                    Some(part) => &geometry.parts[part..=part],
                    None => &geometry.parts[..],
                };
                let corners = parts.iter().flatten().flat_map(|slot| &slot.indices);
                let (mut min, mut max) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
                for &index in corners {
                    let position = geometry.vertices[index as usize].position;
                    min = std::array::from_fn(|axis| det::min(min[axis], position[axis]));
                    max = std::array::from_fn(|axis| det::max(max[axis], position[axis]));
                }
                if min[0] <= max[0] {
                    footprints.push(Footprint::oriented(
                        min,
                        max,
                        placement.at,
                        placement.turn,
                        placement.rotation,
                        placement.scale,
                    ));
                }
            }
        }
        for (index, instance) in self.kept_instances() {
            let Bounds { min, max } = meshes(instance.mesh)
                .map_err(|problem| ZoneCookError::invalid(format!("instances[{index}].mesh"), problem))?;
            let (at, turn, scale) = (instance.at, instance.turn, instance.scale);
            footprints.push(Footprint::oriented(min, max, at, turn, instance.rotation, scale));
        }
        Ok(footprints)
    }

    /// What the `.szone` names of its foliage: the document and each cell's set.
    fn cooked_foliage(&self) -> Option<CookedZoneFoliage> {
        self.foliage.as_ref().map(|foliage| CookedZoneFoliage {
            foliage: foliage.id,
            cells: (foliage.cells.iter())
                .map(|&cell| CookedScatterCell { coord: [cell.x, cell.z], scatter: self.scatter_id(cell) })
                .collect(),
        })
    }

    /// The IDs of the zone's water bodies, each a drawn surface of its own (M6 W3a, [`water`]) and the sea its
    /// coast's (M6 H2), in the document's order.
    pub fn water_bodies(&self) -> impl Iterator<Item = u64> + '_ {
        (self.document.water.iter()).map(|body| sapphire_core::Name::new(&body.name).as_u64())
    }

    /// Whether the document has a river, which its `.szone` reads along its points ([`river`]).
    pub fn has_rivers(&self) -> bool {
        self.document.water.iter().any(|body| body.shape.kind() == sapphire_zone::WaterKind::River)
    }

    /// Each river's reading (M6 H3a, [`river`]), by its body's name, its rapids on the zone's cooked `colliders`
    /// if it names any; or what's wrong with one, by its field.
    pub fn cook_rivers(
        &self,
        colliders: Option<&[u8]>,
    ) -> Result<BTreeMap<String, sapphire_zone::CookedRiver>, ZoneCookError> {
        let colliders = colliders.map(|colliders| self.water_ground.of(colliders)).transpose()?;
        let terrain = self.terrain_field()?;
        let ground = water::WaterGround { colliders: colliders.as_deref(), terrain: terrain.as_deref() };
        let mut rivers = BTreeMap::new();
        for (index, body) in self.document.water.iter().enumerate() {
            let sapphire_zone::WaterShape::River { points } = &body.shape else { continue };
            let reading = river::cook(points, ground).map_err(|(field, problem)| {
                ZoneCookError::invalid(format!("water[{index}].{field}"), problem)
            })?;
            rivers.insert(body.name.clone(), reading);
        }
        Ok(rivers)
    }

    /// The ID of a body's drawn surface.
    pub fn water_id(&self, body: u64) -> AssetId {
        self.id.sub_asset(&sapphire_zone::water::water_part(body))
    }

    /// The body of the document with ID `body`, and its place among the document's.
    fn water_body(&self, body: u64) -> (usize, &sapphire_zone::WaterBody) {
        let found = self
            .document
            .water
            .iter()
            .enumerate()
            .find(|(_, water)| sapphire_core::Name::new(&water.name).as_u64() == body);
        found.expect("only the plan's bodies are drawn")
    }

    /// Cache successful allocations only. Release the lock before cooking any geometry.
    fn water_size(&self, index: usize, cook: Cook) -> Result<(Option<water::Sizes>, u64), ZoneCookError> {
        let mut targets = self.water_sizes.lock().unwrap_or_else(PoisonError::into_inner);
        let sizing = match targets.entry(cook) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(water::Sizing::new(&self.document.water, cook)?)
            }
        };
        Ok((sizing.sizes[index], sizing.room))
    }

    /// What the key of a body's drawn surface holds in place of the document's hash on `cook`: its shape, its
    /// margin, the sizes the zone's water gives it and the triangles' version ([`nav::TRIANGULATION`]: its bed is
    /// the colliders' triangles), the colliders being its dependency, and the terrain's heights and holes if the
    /// zone has terrain (M6 W13a) ([`water`]).
    pub fn water_recipe(&self, body: u64, cook: Cook) -> Result<blake3::Hash, ZoneCookError> {
        let (index, water) = self.water_body(body);
        let terrain = self.terrain.as_ref().map(terrain::TerrainPlan::bed_recipe);
        let (size, room) = self.water_size(index, cook)?;
        if size.is_none() {
            return Ok(water::sea_recipe(water, cook, room, terrain));
        }
        Ok(water::recipe(water, size, terrain))
    }

    /// The terrain's field the water's beds lie on (M6 W13a) and the scatter sets' plants stand on (M6 G2b), if
    /// the zone has terrain: made by the first that asks and kept for the rest.
    fn terrain_field(&self) -> Result<Option<Arc<CookedTerrainField>>, ZoneCookError> {
        let Some(terrain) = &self.terrain else { return Ok(None) };
        let mut field = self.terrain_field.lock().unwrap_or_else(PoisonError::into_inner);
        if field.is_none() {
            *field = Some(Arc::new(terrain.field()?));
        }
        Ok(field.clone())
    }

    /// Cooks a body's drawn surface on `cook`, its bed on the zone's cooked `colliders` if it names any and its
    /// terrain if it has one: the `.swater`'s bytes, read back through the runtime's check.
    pub fn cook_water(
        &self,
        body: u64,
        cook: Cook,
        colliders: Option<&[u8]>,
    ) -> Result<Vec<u8>, ZoneCookError> {
        let (index, water) = self.water_body(body);
        let colliders = colliders.map(|colliders| self.water_ground.of(colliders)).transpose()?;
        let terrain = self.terrain_field()?;
        let ground = water::WaterGround { colliders: colliders.as_deref(), terrain: terrain.as_deref() };
        let (size, room) = self.water_size(index, cook)?;
        let mesh = match size {
            Some(sizes) => water::cook(water, ground, sizes).map_err(|(field, problem)| {
                ZoneCookError::invalid(format!("water[{index}].{field}"), problem)
            })?,
            None => water::cook_sea(water, ground, cook, room),
        };
        let cooked = mesh.to_cooked()?;
        sapphire_zone::WaterMesh::read(&cooked)?;
        Ok(cooked.into_vec())
    }

    /// What the `.szone` names of its drawn water: each lake's and river's surface and the sea's coast (M6 H2),
    /// by its body's name.
    fn cooked_water(&self) -> BTreeMap<String, AssetId> {
        (self.document.water.iter())
            .map(|body| (body.name.clone(), self.water_id(sapphire_core::Name::new(&body.name).as_u64())))
            .collect()
    }

    /// Whether it has grapple anchors (M6 A18), which the `.szone`'s cook holds out of its colliders, if it names
    /// any ([`claims::anchors`]).
    pub fn has_anchors(&self) -> bool {
        !self.document.anchors.is_empty()
    }

    /// Whether it has props (M7 D3b), which the `.szone`'s cook holds to what the simulation stands them on
    /// ([`props::check`]).
    pub fn has_props(&self) -> bool {
        !self.document.props.is_empty()
    }

    /// Whether a placement or an instance names colliders that stand for it, which the `.szone`'s cook then
    /// holds to it ([`claims`]).
    pub fn has_claims(&self) -> bool {
        let placements = self.document.placements.iter().map(|placement| &placement.colliders);
        let instances = self.document.instances.iter().map(|instance| &instance.colliders);
        placements.chain(instances).any(|claims| !claims.is_empty())
    }

    /// Whether its `surfaces` names any collider's kind of ground (M6 A6), which the cook holds to its set
    /// ([`claims::surfaces`]).
    pub fn has_surface_rows(&self) -> bool {
        self.document.surfaces.as_ref().is_some_and(|surfaces| !surfaces.colliders.is_empty())
    }

    /// The triangles of a prefab the plan read, in its own space, all of it at full detail: what a collider
    /// that names it is held to. `field` is what's blamed if it doesn't import.
    fn triangles(&self, prefab: AssetId, field: &str) -> Result<Vec<[Vec3; 3]>, ZoneCookError> {
        self.prefabs[&prefab].triangles(field)
    }

    /// The ID of a place's mesh.
    pub fn part_id(&self, place: Place) -> AssetId {
        self.id.sub_asset(&part_name(place))
    }

    /// The places that have a merged mesh.
    pub fn places(&self) -> impl Iterator<Item = Place> + '_ {
        self.places.keys().copied()
    }

    /// The document as the plan read it.
    pub fn document(&self) -> &ZoneDocument {
        &self.document
    }

    /// Each layer its document names, as it names it, and what its bytes hashed to when the zone was read: what
    /// its key depends on, as it does its `day`.
    pub fn layers(&self) -> impl Iterator<Item = (&str, blake3::Hash)> {
        self.origins.layers.iter().map(|layer| (layer.named.as_str(), layer.hash))
    }

    /// `error`, by the document that holds the entry it names ([`WholeZone::origin`]).
    #[must_use]
    pub fn origin(&self, error: ZoneCookError) -> ZoneCookError {
        self.origins.origin(error)
    }

    /// The layer holding the entry `field` names (`instances[45].mesh`), as the zone names it, its file, and the
    /// field by the entry's own index there (M6 T8b). `None` for the zone's own entries and its other fields.
    #[must_use]
    pub fn locate(&self, field: &str) -> Option<(String, PathBuf, String)> {
        let (layer, local) = self.origins.locate(field)?;
        Some((layer.named.clone(), layer.path.clone(), local))
    }

    /// `field` as a person finds it: as it is for the zone's own, `rooms.zonelayer.ron's placements[1]` for a
    /// layer's (M6 T8b).
    #[must_use]
    pub fn spell(&self, field: &str) -> String {
        self.locate(field).map_or_else(|| field.to_owned(), |(named, _, local)| format!("{named}'s {local}"))
    }

    /// What a place's key holds in place of the document's hash.
    pub fn recipe(&self, place: Place) -> blake3::Hash {
        self.places[&place].recipe
    }

    /// The names of the shapes that have a mesh of their own ([`sapphire_zone::Placement::shape_name`]).
    pub fn shapes(&self) -> impl Iterator<Item = &str> + '_ {
        self.shapes.keys().map(String::as_str)
    }

    /// The ID of a shape's mesh.
    pub fn shape_id(&self, shape: &str) -> AssetId {
        self.id.sub_asset(shape)
    }

    /// What a shape's key holds in place of the document's hash.
    pub fn shape_recipe(&self, shape: &str) -> blake3::Hash {
        self.shapes[shape].recipe
    }

    /// The materials a shape's mesh names, with the field each comes from.
    pub fn shape_materials(&self, shape: &str) -> impl Iterator<Item = (String, AssetId)> + '_ {
        let index = self.shapes[shape].placement;
        self.materials[index].iter().map(move |(slot, &id)| (format!("placements[{index}].{slot}"), id))
    }

    /// A shape's prefab's ID, document's path and that document's hash when the plan read it, for a key.
    pub fn shape_prefab_file(&self, shape: &str) -> (AssetId, &Path, blake3::Hash) {
        let id = self.document.placements[self.shapes[shape].placement].prefab;
        let prefab = &self.prefabs[&id];
        (id, prefab.path.as_path(), prefab.hash)
    }

    /// About how many source bytes a shape's cook starts from.
    pub fn shape_source_bytes(&self, shape: &str) -> u64 {
        self.prefabs[&self.document.placements[self.shapes[shape].placement].prefab].document_bytes
    }

    /// A shape's geometry: its prefab mirrored as its placements are, in the prefab's own space, with its
    /// slots named and bound as [`Self::merge`]'s are.
    pub fn merge_shape(
        &self,
        shape: &str,
        detail: Detail,
    ) -> Result<(ImportedMesh, BTreeMap<String, AssetId>), ZoneCookError> {
        let index = self.shapes[shape].placement;
        let field = format!("placements[{index}]");
        let mirror = Mat4::from_scale(Vec3::from(self.document.placements[index].mirror()));
        let mut by_material = BTreeMap::new();
        let piece = Piece { placement: index, part: None };
        self.place_piece(piece, mirror, &field, detail, &mut by_material)?;
        if by_material.values().all(|merged: &Merged| merged.indices.is_empty()) {
            return Err(ZoneCookError::invalid(field, "it has no triangles to draw"));
        }
        Ok(mesh_of(by_material))
    }

    /// The plan with its cells' proxies, if `settings` ask for them (M6 J7b): only then does it read the assemblies
    /// its instances draw, for their triangles, so a zone that doesn't ask reads and checks what it did. `prefabs`
    /// is [`prefab_sources`], as [`Self::new`] took.
    pub fn with_proxies(
        mut self,
        settings: &ZoneSettings,
        prefabs: &HashMap<AssetId, SourceAsset>,
        files: &Sources,
    ) -> Result<Self, ZoneCookError> {
        // A zone's levels are simplified from what it places: no node of a source is a level of it (M6 C14).
        if settings.lods.is_authored() || settings.proxies.as_ref().is_some_and(LodSettings::is_authored) {
            let field = if settings.lods.is_authored() { "lods" } else { "proxies" };
            return Err(ZoneCookError::invalid(
                format!("the sidecar's `{field}`"),
                "a zone's levels are always simplified from what it places: take `authored` out",
            ));
        }
        if settings.proxies.is_none() {
            return Ok(self);
        }
        for (index, instance) in self.document.instances.iter().enumerate() {
            let (Entry::Vacant(entry), Some(source)) =
                (self.prefabs.entry(instance.mesh), prefabs.get(&instance.mesh))
            else {
                continue;
            };
            let read = Prefab::read(source, &format!("instances[{index}]"), files)
                .map_err(|error| self.origins.origin(error));
            entry.insert(read?);
        }
        let plan = Self { proxied: true, ..self };
        // Once, for every proxy's key and merge: each scan walks every cell's instances.
        let materials: BTreeSet<AssetId> = (plan.proxy_cells().into_iter())
            .flat_map(|cell| plan.proxy_materials(cell))
            .map(|(_, id)| id)
            .collect();
        Ok(Self { palette: materials.into_iter().collect(), ..plan })
    }

    /// The cells a proxy stands in for, when the sidecar asks (M6 J7b): each with a merged mesh or an instance.
    pub fn proxy_cells(&self) -> Vec<CellCoord> {
        if !self.proxied {
            return Vec::new();
        }
        let instanced = (self.document.instances.iter())
            .map(|instance| self.document.place_of(instance.at, instance.backdrop));
        let cells: BTreeSet<CellCoord> = (self.places.keys().copied())
            .chain(instanced)
            .filter_map(|place| match place {
                Place::Cell(cell) => Some(cell),
                Place::Backdrop => None,
            })
            .collect();
        cells.into_iter().collect()
    }

    /// The ID of a cell's proxy.
    pub fn proxy_id(&self, cell: CellCoord) -> AssetId {
        self.id.sub_asset(&proxy_name(cell))
    }

    /// The ID of the proxies' material ([`proxy`]).
    pub fn proxy_material_id(&self) -> AssetId {
        self.id.sub_asset(proxy::MATERIAL_NAME)
    }

    /// The ID of the proxy material's palette `map` ([`proxy`]).
    pub fn proxy_map_id(&self, map: proxy::PaletteMap) -> AssetId {
        self.id.sub_asset(&map.sub_asset())
    }

    /// What the proxies' palettes' and material's keys hold in place of the document's hash: the palette's
    /// materials, in order (their documents and maps are their dependencies).
    pub fn proxy_palette_recipe(&self) -> blake3::Hash {
        blake3::hash(&postcard::to_allocvec(&self.proxy_palette()).expect("IDs always encode"))
    }

    /// The materials any of the zone's proxies draw, ascending by ID: the palette's tiles, in order ([`proxy`]).
    pub fn proxy_palette(&self) -> &[AssetId] {
        &self.palette
    }

    /// The document's instances a cooked zone places in `cell`, by index.
    fn instances_in(&self, cell: CellCoord) -> impl Iterator<Item = usize> + '_ {
        let document = &self.document;
        (document.instances.iter().enumerate())
            .filter(move |(_, instance)| {
                document.place_of(instance.at, instance.backdrop) == Place::Cell(cell)
            })
            .map(|(index, _)| index)
    }

    /// The assemblies a cell's instances draw, each once: one that isn't an assembly the proxy's cook refuses.
    fn instance_prefabs_in(&self, cell: CellCoord) -> BTreeSet<AssetId> {
        (self.instances_in(cell))
            .map(|index| self.document.instances[index].mesh)
            .filter(|mesh| self.prefabs.contains_key(mesh))
            .collect()
    }

    /// What a proxy's key holds in place of the document's hash: its cell's recipe, where its instances stand, and
    /// the material each slot of their assemblies is bound to, which their sidecars say and no other key does: the
    /// assemblies' documents are its dependencies, and they name slots alone.
    pub fn proxy_recipe(&self, cell: CellCoord) -> blake3::Hash {
        let place = self.places.get(&Place::Cell(cell)).map(|plan| *plan.recipe.as_bytes());
        let instances: Vec<InstanceRecipe> = (self.instances_in(cell))
            .map(|index| InstanceRecipe::of(&self.document.instances[index]))
            .collect();
        let bindings: BTreeMap<AssetId, &BTreeMap<String, AssetId>> =
            (self.instance_prefabs_in(cell).into_iter())
                .map(|id| (id, &self.prefabs[&id].bindings))
                .collect();
        // Where each of its materials' tiles lies is the palette's whole order.
        let palette = self.proxy_palette();
        // Even a cell made entirely of instances pins its proxy to grid lines.
        let grid = self.document.grid.cell_size;
        let encoded =
            postcard::to_allocvec(&(place, instances, bindings, palette, grid, self.proxy_material_id()))
                .expect("a proxy's recipe always encodes");
        blake3::hash(&encoded)
    }

    /// The materials a cell's proxy names, with the field each comes from: its pieces', and its instances'
    /// assemblies' sidecars'.
    pub fn proxy_materials(&self, cell: CellCoord) -> Vec<(String, AssetId)> {
        let place = Place::Cell(cell);
        let mut materials: Vec<(String, AssetId)> =
            if self.places.contains_key(&place) { self.materials_in(place).collect() } else { Vec::new() };
        for index in self.instances_in(cell) {
            if let Some(prefab) = self.prefabs.get(&self.document.instances[index].mesh) {
                let named =
                    prefab.bindings.iter().map(|(slot, &id)| (format!("instances[{index}].{slot}"), id));
                materials.extend(named);
            }
        }
        materials
    }

    /// A proxy's prefabs' IDs, documents' paths and hashes when the plan read them, for a key: its cell's, and its
    /// instances' assemblies.
    pub fn proxy_prefab_files(&self, cell: CellCoord) -> Vec<(AssetId, &Path, blake3::Hash)> {
        let place = Place::Cell(cell);
        let mut ids = self.instance_prefabs_in(cell);
        if self.places.contains_key(&place) {
            ids.extend(self.prefabs_in(place).map(|(id, _)| id));
        }
        ids.into_iter().map(|id| (id, self.prefabs[&id].path.as_path(), self.prefabs[&id].hash)).collect()
    }

    /// About how many source bytes a proxy's cook starts from.
    pub fn proxy_source_bytes(&self, cell: CellCoord) -> u64 {
        self.proxy_prefab_files(cell).iter().map(|&(id, ..)| self.prefabs[&id].document_bytes).sum()
    }

    /// A cell's proxy's geometry, before it's simplified (M6 J7b): its pieces merged as [`Self::merge`] merges
    /// them, and each of its instances' assemblies placed as the zone places the instance, bound by its sidecar;
    /// a submesh a material, each vertex reading its material's palette tile ([`proxy::palette_uv`]) and
    /// welded with those it then matches. Fails on an instance whose mesh isn't an assembly, whose triangles
    /// the plan can't read.
    pub fn merge_proxy(&self, cell: CellCoord, detail: Detail) -> Result<ImportedMesh, ZoneCookError> {
        let mut by_material: BTreeMap<AssetId, Merged> = BTreeMap::new();
        if let Some(plan) = self.places.get(&Place::Cell(cell)) {
            for &piece in &plan.pieces {
                let placement = &self.document.placements[piece.placement];
                let field = format!("placements[{}]", piece.placement);
                let transform = placement_transform(placement.at, placement.orientation(), placement.scale);
                self.place_piece(piece, transform, &field, detail, &mut by_material)?;
            }
        }
        for index in self.instances_in(cell) {
            let instance = &self.document.instances[index];
            let field = format!("instances[{index}].mesh");
            let Some(prefab) = self.prefabs.get(&instance.mesh) else {
                let problem = format!(
                    "{} isn't an assembly of this content tree, and a cell's proxy merges only assemblies",
                    instance.mesh
                );
                return Err(ZoneCookError::invalid(field, problem));
            };
            let transform = placement_transform(instance.at, instance.orientation(), instance.scale);
            let what = (instance.mesh, None);
            self.place_prefab(what, &prefab.bindings, transform, &field, detail, &mut by_material)?;
        }
        if by_material.values().all(|merged| merged.indices.is_empty()) {
            return Err(ZoneCookError::invalid(proxy_name(cell), "it has no triangles to draw"));
        }
        let palette = self.proxy_palette();
        for (material, merged) in &mut by_material {
            let tile = palette.binary_search(material).expect("the palette holds every proxy's materials");
            let uv = proxy::palette_uv(tile, palette.len());
            merged.weld_at(uv);
        }
        Ok(mesh_of(by_material).0)
    }

    /// The prefabs a place's pieces place, each once.
    fn prefabs_in(&self, place: Place) -> impl Iterator<Item = (AssetId, &Prefab)> + '_ {
        let ids: BTreeSet<AssetId> = self.places[&place]
            .pieces
            .iter()
            .map(|piece| self.document.placements[piece.placement].prefab)
            .collect();
        ids.into_iter().map(|id| (id, &self.prefabs[&id]))
    }

    /// The materials a place's pieces name, with the field each comes from.
    pub fn materials_in(&self, place: Place) -> impl Iterator<Item = (String, AssetId)> + '_ {
        self.places[&place].pieces.iter().flat_map(|piece| {
            let index = piece.placement;
            self.materials[index].iter().map(move |(slot, &id)| (format!("placements[{index}].{slot}"), id))
        })
    }

    /// A place's prefabs' IDs, documents' paths, and those documents' hashes when the plan read them,
    /// for a key: one that changed since is the caller's to refuse.
    pub fn prefab_files_in(&self, place: Place) -> Vec<(AssetId, &Path, blake3::Hash)> {
        self.prefabs_in(place).map(|(id, prefab)| (id, prefab.path.as_path(), prefab.hash)).collect()
    }

    /// About how many source bytes a place's cook starts from, for what it's taken to hold.
    pub fn source_bytes_in(&self, place: Place) -> u64 {
        self.prefabs_in(place).map(|(_, prefab)| prefab.document_bytes).sum()
    }

    /// A place's merged geometry, importing whichever of its prefabs no cell has yet in `detail`.
    /// Fails on a piece that reaches too far from its cell, on a slot with no material and on nothing
    /// to draw, each by the placement's field. The mesh's slots are named by their materials' IDs: the
    /// map this returns as well binds them.
    pub fn merge(
        &self,
        place: Place,
        detail: Detail,
    ) -> Result<(ImportedMesh, BTreeMap<String, AssetId>), ZoneCookError> {
        let grid = self.document.grid;
        let mut by_material: BTreeMap<AssetId, Merged> = BTreeMap::new();
        for &piece in &self.places[&place].pieces {
            let placement = &self.document.placements[piece.placement];
            let field = match piece.part {
                Some(part) => format!("placements[{}].place[{part}]", piece.placement),
                None => format!("placements[{}]", piece.placement),
            };
            let transform = placement_transform(placement.at, placement.orientation(), placement.scale);
            let bounds = self.place_piece(piece, transform, &field, detail, &mut by_material)?;
            if let (Place::Cell(cell), Some(bounds)) = (place, bounds)
                && let Some(reach) = grid.overreach(cell, bounds)
            {
                let problem = format!(
                    "reaches {reach} m past cell ({}, {}), more than a cell's {} m: set `backdrop`, or `split` it",
                    cell.x, cell.z, grid.cell_size
                );
                return Err(ZoneCookError::invalid(field, problem));
            }
        }
        if by_material.values().all(|merged| merged.indices.is_empty()) {
            return Err(ZoneCookError::invalid(
                format!("placements in {}", part_name(place)),
                "they have no triangles to draw",
            ));
        }
        Ok(mesh_of(by_material))
    }

    /// Adds `piece`'s triangles, placed by `transform`, to `by_material`, and says what bounds they have there.
    fn place_piece(
        &self,
        piece: Piece,
        transform: Mat4,
        field: &str,
        detail: Detail,
        by_material: &mut BTreeMap<AssetId, Merged>,
    ) -> Result<Option<Bounds>, ZoneCookError> {
        let placement = &self.document.placements[piece.placement];
        let materials = &self.materials[piece.placement];
        self.place_prefab((placement.prefab, piece.part), materials, transform, field, detail, by_material)
    }

    /// Adds the triangles of the prefab `id` (of its top-level placement `part`, or all of it), its slots bound by
    /// `materials` and placed by `transform`, to `by_material`, and says what bounds they have there.
    fn place_prefab(
        &self,
        (id, part): (AssetId, Option<usize>),
        materials: &BTreeMap<String, AssetId>,
        transform: Mat4,
        field: &str,
        detail: Detail,
        by_material: &mut BTreeMap<AssetId, Merged>,
    ) -> Result<Option<Bounds>, ZoneCookError> {
        let prefab = &self.prefabs[&id];
        let geometry = prefab.geometry(detail).map_err(|source| ZoneCookError::Prefab {
            field: field.to_owned(),
            path: prefab.path.clone(),
            source: Box::new(source),
        })?;
        let placing = Placing::new(transform);
        let parts = match part {
            Some(part) => std::slice::from_ref(&geometry.parts[part]),
            None => geometry.parts.as_slice(),
        };
        let mut bounds: Option<Bounds> = None;
        let mut placed = HashMap::new();
        for triangles in parts.iter().flatten() {
            let slot = &geometry.slots[triangles.slot];
            let material = materials.get(slot).copied().ok_or_else(|| {
                let problem = format!(
                    "draws in slot `{slot}`, which {}'s sidecar doesn't bind, and a cell's mesh names only \
                     material assets",
                    prefab.path.display()
                );
                ZoneCookError::invalid(field, problem)
            })?;
            let merged = by_material.entry(material).or_default();
            for corners in triangles.indices.as_chunks::<3>().0 {
                let mut corners = *corners;
                if placing.mirrors {
                    corners.swap(1, 2);
                }
                for corner in corners {
                    let index = *placed.entry((material, corner)).or_insert_with(|| {
                        let vertex = placing.vertex(&geometry.vertices[corner as usize]);
                        let more = Bounds { min: vertex.position, max: vertex.position };
                        bounds = Some(bounds.map_or(more, |bounds| bounds.union(more)));
                        merged.vertices.push(vertex);
                        (merged.vertices.len() - 1) as u32
                    });
                    merged.indices.push(index);
                }
            }
        }
        Ok(bounds)
    }
}

/// A material's share of a place's mesh.
#[derive(Default)]
struct Merged {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

impl Merged {
    /// Gives every vertex the texture coordinates `uv` and welds those that are then the same (M6 J7b: a
    /// proxy's, whose material's tile is all its texture), so a seam that was only the texture's goes.
    fn weld_at(&mut self, uv: [f32; 2]) {
        type Key = ([u32; 3], [u32; 3], [u8; 3], VertexFlags);
        let mut welded: HashMap<Key, u32> = HashMap::new();
        let mut vertices = Vec::new();
        let remap: Vec<u32> = (self.vertices.iter())
            .map(|vertex| {
                let key = (
                    optimize::weld_key(vertex.position),
                    optimize::weld_key(vertex.normal),
                    vertex.color,
                    vertex.flags,
                );
                *welded.entry(key).or_insert_with(|| {
                    vertices.push(Vertex { uv, ..*vertex });
                    (vertices.len() - 1) as u32
                })
            })
            .collect();
        for index in &mut self.indices {
            *index = remap[*index as usize];
        }
        self.vertices = vertices;
    }
}

/// The mesh of a place's materials: a submesh for each, by ascending ID.
fn mesh_of(by_material: BTreeMap<AssetId, Merged>) -> (ImportedMesh, BTreeMap<String, AssetId>) {
    let mut mesh = ImportedMesh::default();
    let mut submeshes = Vec::with_capacity(by_material.len());
    let mut bindings = BTreeMap::new();
    for (material, merged) in by_material {
        let name = material.to_string();
        let base = mesh.vertices.len() as u32;
        submeshes.push(Submesh {
            first_index: mesh.indices.len() as u32,
            index_count: merged.indices.len() as u32,
            material: mesh.materials.len() as u32,
        });
        mesh.indices.extend(merged.indices.into_iter().map(|index| base + index));
        mesh.vertices.extend(merged.vertices);
        mesh.materials.push(ImportedMaterial { name: name.clone(), generated: Default::default() });
        bindings.insert(name, material);
    }
    mesh.authored_outline = vec![false; mesh.vertices.len()];
    mesh.lods = vec![Lod { vertex_count: mesh.vertices.len() as u32, error: 0.0, submeshes }];
    (mesh, bindings)
}

/// How a piece's vertices land in the zone.
struct Placing {
    transform: Mat4,
    normals: Mat3,
    /// A mirroring transform turns the winding inside out.
    mirrors: bool,
}

impl Placing {
    fn new(transform: Mat4) -> Self {
        let linear = Mat3::from_mat4(transform);
        Self { transform, normals: linear.inverse().transpose(), mirrors: linear.determinant() < 0.0 }
    }

    /// `vertex`, placed. Its texture coordinates stay the prefab's, so a placed copy looks like its
    /// prefab, and the outline normal is the bake's to make.
    fn vertex(&self, vertex: &Vertex) -> Vertex {
        let normal = (self.normals * Vec3::from(vertex.normal)).normalize_or_zero();
        Vertex {
            position: self.transform.transform_point3(Vec3::from(vertex.position)).to_array(),
            normal: normal.to_array(),
            outline_normal: normal.to_array(),
            ..*vertex
        }
    }
}

/// Reads and checks the ambience document `id` names among `sources`, which the zone names at `field` (M6 V9).
fn read_ambience(
    field: &str,
    id: AssetId,
    sources: &HashMap<AssetId, SourceAsset>,
    files: &Sources,
) -> Result<AmbienceFile, ZoneCookError> {
    let source = sources
        .get(&id)
        .filter(|source| matches!(source.meta.importer, ImportSettings::Ambience(_)))
        .ok_or_else(|| {
            ZoneCookError::invalid(field, format!("{id} isn't an ambience document of this content tree"))
        })?;
    let path = source.path.clone();
    let (bytes, hash) = read_hashed(&path, files)?;
    let ambience = crate::ambience::read(&bytes).map_err(|error| match error {
        crate::ambience::AmbienceCookError::Encoding(utf8) => ZoneCookError::Encoding(utf8),
        crate::ambience::AmbienceCookError::Document(source) => {
            ZoneCookError::invalid(field, format!("{}: {source}", path.display()))
        }
    })?;
    Ok(AmbienceFile { id, hash, path, ambience })
}

impl FoliagePlan {
    /// Reads and checks the foliage document `id` names among `sources`, and plans its cells on the zone `plan`'s
    /// grid, holding the splines its rules name to the zone's.
    fn read(
        id: AssetId,
        plan: &ZonePlan,
        sources: &HashMap<AssetId, SourceAsset>,
        files: &Sources,
    ) -> Result<Self, ZoneCookError> {
        let source = sources
            .get(&id)
            .filter(|source| matches!(source.meta.importer, ImportSettings::Foliage(_)))
            .ok_or_else(|| {
                ZoneCookError::invalid(
                    "foliage",
                    format!("{id} isn't a foliage document of this content tree"),
                )
            })?;
        let path = source.path.clone();
        let (bytes, hash) = read_hashed(&path, files)?;
        let error = |source| ZoneCookError::Foliage { path: path.clone(), source };
        let document = foliage::read(&bytes).map_err(|cook| match cook {
            foliage::FoliageCookError::Encoding(utf8) => ZoneCookError::Encoding(utf8),
            foliage::FoliageCookError::Document(source) => error(source),
        })?;
        let zone = &plan.document;
        let cells = document.cells(zone.grid).map_err(error)?;
        Surroundings::new(zone, Vec::new()).check(&document)?;
        let water = document.avoids(|avoid| matches!(avoid, Avoid::Water { .. }));
        let placements = document.avoids(|avoid| matches!(avoid, Avoid::Placements { .. }));
        let around = AroundRecipe {
            splines: document
                .avoids(|avoid| matches!(avoid, Avoid::Splines { .. }))
                .then_some(&zone.splines[..]),
            water: if water { zone.water.iter().map(|body| &body.shape).collect() } else { Vec::new() },
            placements: placements.then(|| plan.cell_pieces()),
            instances: placements
                .then(|| plan.kept_instances().map(|(_, instance)| InstanceRecipe::of(instance)).collect()),
        };
        let around =
            blake3::hash(&postcard::to_allocvec(&around).expect("a zone's surroundings always encode"));
        let strokes = Self::read_strokes(&document, &path, zone.grid, sources, files)?;
        // Hash the versioned document in its canonical spelling. Each cell
        // keys its own stroke tile separately.
        let unstroked = FoliageDocument { strokes: Vec::new(), ..document.clone() };
        let encoded = sapphire_serialize::to_ron(&unstroked)
            .map_err(|source| error(ZoneError::Document(Box::new(source))))?;
        let unstroked = blake3::hash(encoded.as_bytes());
        let far = document.impostor_kinds().next().is_some();
        Ok(Self {
            id,
            hash,
            unstroked,
            path,
            trunks: document.has_trunks(),
            far,
            document,
            cells,
            around,
            ground: Default::default(),
            surroundings: Mutex::default(),
            strokes,
        })
    }

    /// Reads and checks each tile of strokes `document` names (M6 G7), found among `sources` by its sidecar's ID:
    /// a foliage tile, of its entry's cell on `grid`.
    fn read_strokes(
        document: &FoliageDocument,
        path: &Path,
        grid: Grid,
        sources: &HashMap<AssetId, SourceAsset>,
        files: &Sources,
    ) -> Result<BTreeMap<CellCoord, StrokeFile>, ZoneCookError> {
        let mut strokes = BTreeMap::new();
        for (index, entry) in document.strokes.iter().enumerate() {
            let refuse = |problem: String| ZoneCookError::Foliage {
                path: path.to_owned(),
                source: ZoneError::Invalid { field: format!("strokes[{index}].tile"), problem },
            };
            let source = sources
                .get(&entry.tile)
                .filter(|source| matches!(source.meta.importer, ImportSettings::FoliageTile(_)))
                .ok_or_else(|| refuse(format!("{} isn't a foliage tile of this content tree", entry.tile)))?;
            let tile = source.path.clone();
            let (bytes, hash) = read_hashed(&tile, files)?;
            let cell = CellCoord { x: entry.cell[0], z: entry.cell[1] };
            StrokeTile::read(&bytes)
                .and_then(|read| read.check_on(grid, cell))
                .map_err(|problem| refuse(format!("{}: {problem}", tile.display())))?;
            strokes.insert(cell, StrokeFile { id: entry.tile, path: tile, bytes, hash });
        }
        Ok(strokes)
    }

    /// Whether a rule or grass keeps off the zone's placements.
    fn avoids_placements(&self) -> bool {
        self.document.avoids(|avoid| matches!(avoid, Avoid::Placements { .. }))
    }

    /// A placement error, blamed on the document.
    fn error(&self, error: ZoneCookError) -> ZoneCookError {
        match error {
            ZoneCookError::Zone(source) => ZoneCookError::Foliage { path: self.path.clone(), source },
            other => other,
        }
    }
}

impl Prefab {
    fn read(source: &SourceAsset, field: &str, files: &Sources) -> Result<Self, ZoneCookError> {
        let path = source.path.clone();
        let (bytes, hash) = read_hashed(&path, files)?;
        let assembly = assembly::read(&bytes).map_err(|source| ZoneCookError::Prefab {
            field: field.to_owned(),
            path: path.clone(),
            source: Box::new(source),
        })?;
        let bindings =
            source.meta.importer.mesh().map(|settings| settings.materials.clone()).unwrap_or_default();
        for slot in bindings.keys() {
            if !assembly.slots.iter().any(|spec| spec.name == *slot) {
                let problem =
                    format!("{}'s sidecar binds `{slot}`, which it has no slot for", path.display());
                return Err(ZoneCookError::invalid(field, problem));
            }
        }
        Ok(Self {
            hash,
            document_bytes: bytes.len() as u64,
            path,
            assembly,
            bindings,
            files: files.clone(),
            geometry: Mutex::new([None, None]),
        })
    }

    fn has_slot(&self, slot: &str) -> bool {
        self.assembly.slots.iter().any(|spec| spec.name == slot)
    }

    /// Its triangles in its own space, all of it at full detail. `field` is what's blamed if it doesn't import.
    fn triangles(&self, field: &str) -> Result<Vec<[Vec3; 3]>, ZoneCookError> {
        let geometry = self.geometry(Detail::Full).map_err(|source| ZoneCookError::Prefab {
            field: field.to_owned(),
            path: self.path.clone(),
            source: Box::new(source),
        })?;
        let corner = |index: u32| Vec3::from(geometry.vertices[index as usize].position);
        Ok(geometry
            .parts
            .iter()
            .flatten()
            .flat_map(|triangles| triangles.indices.as_chunks::<3>().0)
            .map(|&[a, b, c]| [corner(a), corner(b), corner(c)])
            .collect())
    }

    /// What it's made of, imported by whichever cell asks first while the others wait, and kept for the whole cook,
    /// which holds each piece to the version its keys hold ([`crate::sources`]).
    fn geometry(&self, detail: Detail) -> Result<Arc<PrefabGeometry>, AssemblyError> {
        let mut geometry = self.geometry.lock().unwrap_or_else(PoisonError::into_inner);
        let geometry = &mut geometry[match detail {
            Detail::Full => 0,
            Detail::Light => 1,
        }];
        if let Some(geometry) = geometry {
            return Ok(Arc::clone(geometry));
        }
        let parts = assembly::import_parts(&self.path, &self.assembly, detail, &self.files)?;
        let imported = Arc::new(PrefabGeometry::new(parts.mesh, &parts.owners, self.assembly.place.len()));
        *geometry = Some(Arc::clone(&imported));
        Ok(imported)
    }
}

/// A zone's document, from its last parse if these bytes have been parsed before. RON's number parser
/// looks for `..` through the whole rest of the document at every number (`Parser::float` and
/// `next_bytes_is_float`, ron 0.12.3), so a parse is quadratic: a second at 3,584 placements, every
/// cook, where everything else in a no-op takes a tenth of that. The copy kept is JSON because a
/// document's optional fields are left out when they're empty, which only a self-describing form reads
/// back; for the same reason a field added or taken away since reads as what a parse would give, or is
/// refused and parsed again.
fn parse_document(
    bytes: &[u8],
    hash: blake3::Hash,
    cache: Option<&Cache>,
) -> Result<ZoneDocument, ZoneCookError> {
    let text = std::str::from_utf8(bytes)?;
    let Some(cache) = cache else {
        return Ok(ZoneDocument::from_ron(text)?);
    };
    let key = CacheKey::parsed(&hash, IMPORTER);
    // Checked as a parse is, since a check added after this was kept bumps no stage: one it fails is parsed
    // again, which says what's wrong from the document itself.
    if let Some(parsed) = cache.get(&key)?
        && let Ok(document) = serde_json::from_slice::<ZoneDocument>(&parsed)
        && document.check().is_ok()
    {
        return Ok(document);
    }
    let document = ZoneDocument::from_ron(text)?;
    cache.put(&key, &serde_json::to_vec(&document).expect("a checked document's numbers are finite"))?;
    Ok(document)
}

/// The lists a layer's entries are appended to, in [`ZoneDocument::with_layers`]' order.
const LAYER_LISTS: [&str; 3] = ["placements", "instances", "lights"];

/// How a zone's layers parse (M6 T8b), as [`IMPORTER`] is how its document does: a layer's parse is kept by its
/// bytes under it. Bump the version whenever that changes.
pub const LAYER_IMPORTER: Stage = Stage { name: "zone layer", version: 2 };

/// A zone document whole (M6 T8b): its own lists with each layer's appended ([`read_whole`]), and where each
/// entry came from, so a refusal after the merge names the document that holds the entry, by its own index.
#[derive(Debug, Clone)]
pub struct WholeZone {
    document: ZoneDocument,
    origins: Origins,
}

/// Where a whole zone's entries came from: how many of each list are the zone's own, then each layer's, in order.
#[derive(Debug, Clone, Default)]
struct Origins {
    own: [usize; 3],
    layers: Vec<LayerRead>,
}

/// A layer a whole zone was read with.
#[derive(Debug, Clone)]
struct LayerRead {
    /// As the zone names it.
    named: String,
    /// Its file.
    path: PathBuf,
    /// What its bytes hashed to.
    hash: blake3::Hash,
    /// How many of each of [`LAYER_LISTS`] it added.
    counts: [usize; 3],
}

fn list_counts(placements: usize, instances: usize, lights: usize) -> [usize; 3] {
    [placements, instances, lights]
}

impl WholeZone {
    /// A zone read with no layers: `document`, whose `layers` must be empty, since it isn't read with them.
    ///
    /// # Panics
    ///
    /// If `document` names layers: [`read_whole`] reads those.
    #[must_use]
    pub fn alone(document: ZoneDocument) -> Self {
        assert!(document.layers.is_empty(), "a zone with layers is read whole, by `read_whole`");
        let own = list_counts(document.placements.len(), document.instances.len(), document.lights.len());
        Self { document, origins: Origins { own, layers: Vec::new() } }
    }

    /// The zone whole.
    #[must_use]
    pub const fn document(&self) -> &ZoneDocument {
        &self.document
    }

    /// Each layer its document names, as it names it, and what its bytes hashed to when it was read.
    pub fn layers(&self) -> impl Iterator<Item = (&str, blake3::Hash)> {
        self.origins.layers.iter().map(|layer| (layer.named.as_str(), layer.hash))
    }

    /// `error`, by the document that holds the entry it names: [`ZoneCookError::Layer`], the field by the layer's
    /// own index, if a layer holds it; as it is if the zone does, or it names no entry.
    #[must_use]
    pub fn origin(&self, error: ZoneCookError) -> ZoneCookError {
        self.origins.origin(error)
    }
}

impl Origins {
    fn origin(&self, mut error: ZoneCookError) -> ZoneCookError {
        let field = match &mut error {
            ZoneCookError::Zone(ZoneError::Invalid { field, .. }) | ZoneCookError::Prefab { field, .. } => {
                field
            }
            _ => return error,
        };
        let Some((layer, local)) = self.locate(field) else { return error };
        *field = local;
        ZoneCookError::Layer { named: layer.named.clone(), path: layer.path.clone(), source: Box::new(error) }
    }

    /// The layer and `field` by its index there, if `field` names an entry a layer added.
    fn locate(&self, field: &str) -> Option<(&LayerRead, String)> {
        let (list, rest) = field.split_once('[')?;
        let which = LAYER_LISTS.iter().position(|name| *name == list)?;
        let (index, rest) = rest.split_once(']')?;
        let mut index: usize = index.parse().ok()?;
        index = index.checked_sub(self.own[which])?;
        for layer in &self.layers {
            if index < layer.counts[which] {
                return Some((layer, format!("{list}[{index}]{rest}")));
            }
            index -= layer.counts[which];
        }
        None
    }
}

/// The zone document at `path` whole (M6 T8b): its own, from `bytes` (its last parse if these bytes have been parsed
/// before), with each layer its `layers` name read from its directory and appended, in that order
/// ([`ZoneDocument::with_layers`]), each layer's parse kept by its bytes as the zone's is. What the cook plans and
/// `check`'s `zone-document` rule reads, so neither sees a zone without its layers. `root` is the content tree's. A
/// layer outside it, one that can't be read and one that doesn't read as a layer are refused by the zone's field
/// naming it, as `with_layers` refuses the rest.
pub fn read_whole(
    path: &Path,
    bytes: &[u8],
    root: &Path,
    cache: Option<&Cache>,
) -> Result<WholeZone, ZoneCookError> {
    read_whole_as(path, bytes, blake3::hash(bytes), root, cache, &Sources::default())
}

/// [`read_whole`] of `bytes`, which hash to `hash`, reading its layers through `files` (M6 C11).
pub fn read_whole_as(
    path: &Path,
    bytes: &[u8],
    hash: blake3::Hash,
    root: &Path,
    cache: Option<&Cache>,
    files: &Sources,
) -> Result<WholeZone, ZoneCookError> {
    let document = parse_document(bytes, hash, cache)?;
    if document.layers.is_empty() {
        return Ok(WholeZone::alone(document));
    }
    let own = list_counts(document.placements.len(), document.instances.len(), document.lights.len());
    let layer_files = layer_files(path, &document, root, files)?;
    let mut origins = Origins { own, layers: Vec::with_capacity(layer_files.len()) };
    let mut layers = Vec::with_capacity(layer_files.len());
    for (at, (named, file, bytes, hash)) in layer_files.into_iter().enumerate() {
        let layer = parse_layer(&format!("layers[{at}]"), named, &bytes, hash, cache)?;
        origins.layers.push(LayerRead {
            named: named.to_owned(),
            path: file,
            hash,
            counts: list_counts(layer.placements.len(), layer.instances.len(), layer.lights.len()),
        });
        layers.push(layer);
    }
    let document = document.with_layers(layers).map_err(|error| origins.origin(error.into()))?;
    Ok(WholeZone { document, origins })
}

/// The layer `named` from `bytes`, its last parse if these bytes have been parsed before, as [`parse_document`]
/// keeps the zone's. Refused by `field`, the zone's field naming it.
fn parse_layer(
    field: &str,
    named: &str,
    bytes: &[u8],
    hash: blake3::Hash,
    cache: Option<&Cache>,
) -> Result<ZoneLayer, ZoneCookError> {
    let key = CacheKey::parsed(&hash, LAYER_IMPORTER);
    if let Some(cache) = cache
        && let Some(parsed) = cache.get(&key)?
        && let Ok(layer) = serde_json::from_slice::<ZoneLayer>(&parsed)
        && layer.check().is_ok()
    {
        return Ok(layer);
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|error| ZoneCookError::invalid(field, format!("{named:?} isn't UTF-8: {error}")))?;
    let layer = ZoneLayer::from_ron(text).map_err(|error| {
        ZoneCookError::invalid(field, format!("{named:?} doesn't read as a layer: {error}"))
    })?;
    if let Some(cache) = cache {
        cache.put(&key, &serde_json::to_vec(&layer).expect("a checked layer's numbers are finite"))?;
    }
    Ok(layer)
}

/// A layer as [`layer_files`] finds it: as its zone names it, its file, the file's bytes and their hash.
type LayerFile<'a> = (&'a str, PathBuf, Vec<u8>, blake3::Hash);

/// Each layer the zone document at `path` names, as it names it, with its file and the file's bytes, in `layers`'
/// order. `root` is the content tree's, which a layer must be in, since a cook of the tree is all that holds it to
/// the zone. Two names that resolve to one file name it twice, which the zone's own check, by the names' parts,
/// can't always see: a part that is a link, or a name that differs only in case on a file system that ignores it.
fn layer_files<'a>(
    path: &Path,
    document: &'a ZoneDocument,
    root: &Path,
    hashes: &Sources,
) -> Result<Vec<LayerFile<'a>>, ZoneCookError> {
    fn inside(path: &Path) -> Vec<Component<'_>> {
        path.components().filter(|part| !matches!(part, Component::CurDir)).collect()
    }
    let root = inside(root);
    let mut seen: BTreeMap<PathBuf, usize> = BTreeMap::new();
    let mut files = Vec::with_capacity(document.layers.len());
    for (at, named) in document.layers.iter().enumerate() {
        let field = format!("layers[{at}]");
        let file = character_maps::resolve_input(path, named).map_err(|_| {
            ZoneCookError::invalid(field.clone(), format!("{named:?} isn't a path from here"))
        })?;
        if !inside(&file).starts_with(&root) {
            let problem = format!("{named:?} is outside the content tree, which a zone's layers are in");
            return Err(ZoneCookError::invalid(field, problem));
        }
        let (bytes, hash) = hashes.read(&file).map_err(|error| {
            ZoneCookError::invalid(field.clone(), format!("{named:?} can't be read: {error}"))
        })?;
        let resolved = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
        // Named as its file is, case and all, each directory on the way too: a file system that ignores case
        // reads a name another refuses, so every system refuses it alike.
        if let Some(part) = miscased(path, named) {
            let problem = format!(
                "{named:?} has {part:?}, which its directory doesn't list as written: name a layer as its file and \
                 directories are, case and all, so every system reads it"
            );
            return Err(ZoneCookError::invalid(field, problem));
        }
        if let Some(first) = seen.insert(resolved, at) {
            let problem = format!("{named:?} is the file `layers[{first}]` names: a zone names a layer once");
            return Err(ZoneCookError::invalid(field, problem));
        }
        files.push((named.as_str(), file, bytes, hash));
    }
    Ok(files)
}

/// The first part of `named`, a layer's name from the zone's directory, that the directory it's in doesn't list by
/// exactly that name, if one doesn't (M6 T8b): a name in another case, ASCII or not, that a file system folding
/// case reads and another doesn't. Each part is looked for in a listing of the directory so far, from the zone's
/// directory as it is on disk, through links alike.
fn miscased(zone: &Path, named: &str) -> Option<String> {
    let directory =
        zone.parent().filter(|directory| !directory.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut at = std::fs::canonicalize(directory).ok()?;
    for part in Path::new(named).components() {
        match part {
            Component::Normal(part) => {
                let listed = std::fs::read_dir(&at)
                    .ok()?
                    .filter_map(Result::ok)
                    .any(|entry| entry.file_name() == part);
                if !listed {
                    return Some(part.to_string_lossy().into_owned());
                }
                at.push(part);
            }
            Component::ParentDir => {
                at.pop();
            }
            _ => {}
        }
    }
    None
}

/// The file at `path` and its hash, held to the version the cook first met ([`crate::sources`]).
pub(crate) fn read_hashed(path: &Path, files: &Sources) -> Result<(Vec<u8>, blake3::Hash), ZoneCookError> {
    files.read(path).map_err(|source| ZoneCookError::Read { path: path.to_owned(), source })
}

/// Where the document `relative` that the zone at `zone` names in `field` is, refused by that field if it can't be
/// a path from the zone's directory.
pub fn document_path(zone: &Path, field: &str, relative: &str) -> Result<PathBuf, ZoneCookError> {
    character_maps::resolve_input(zone, relative)
        .map_err(|_| ZoneCookError::invalid(field, format!("{relative:?} isn't a path from here")))
}

/// Reads the file a zone's `day` or `rigs` names, from the document's directory.
pub fn read_document(
    zone: &Path,
    field: &str,
    relative: &str,
    files: &Sources,
) -> Result<(PathBuf, Vec<u8>), ZoneCookError> {
    let path = document_path(zone, field, relative)?;
    let (bytes, _) = read_hashed(&path, files)?;
    Ok((path, bytes))
}

/// `bytes` as a `day` document's text, checked as the runtime will read it.
fn day_text(bytes: Vec<u8>) -> Result<String, ZoneCookError> {
    let text = String::from_utf8(bytes)
        .map_err(|error| ZoneCookError::invalid("day", format!("it isn't UTF-8: {error}")))?;
    let day = TodTimeline::from_ron(&text)
        .map_err(|error| ZoneCookError::invalid("day", format!("it doesn't read: {error}")))?;
    // The stage takes it in place of its own, which must key every group (`TimeOfDay::set_timeline`).
    if !day.is_complete() {
        return Err(ZoneCookError::invalid("day", "it doesn't key every group a stage's day must"));
    }
    Ok(text)
}

/// The text of each look a zone's atmosphere volumes name (M6 V1), in [`ZoneDocument::volume_looks`]' order, each
/// read from the document's directory once and checked as the runtime will read it, a refusal naming the first
/// volume that names it.
pub fn volume_looks(
    zone: &Path,
    document: &ZoneDocument,
    files: &Sources,
) -> Result<Vec<String>, ZoneCookError> {
    look_fields(document)
        .into_iter()
        .map(|(field, look)| read_look(zone, &field, look, files).and_then(|bytes| look_text(&field, bytes)))
        .collect()
}

/// The bytes of the look `look` a zone's volume names at `field`, from the zone's directory: a look that isn't
/// there is refused by the field, as a look that doesn't read is.
pub fn read_look(zone: &Path, field: &str, look: &str, files: &Sources) -> Result<Vec<u8>, ZoneCookError> {
    match read_document(zone, field, look, files) {
        Ok((_, bytes)) => Ok(bytes),
        Err(ZoneCookError::Read { source, .. }) => {
            Err(ZoneCookError::invalid(field, format!("{look:?} can't be read: {source}")))
        }
        Err(error) => Err(error),
    }
}

/// Each look a zone's atmosphere volumes name, in [`ZoneDocument::volume_looks`]' order, with the field of the
/// first volume naming it: what a refusal of the file names.
pub fn look_fields(document: &ZoneDocument) -> Vec<(String, &str)> {
    document
        .volume_looks()
        .into_iter()
        .map(|look| {
            let index =
                document.volumes.iter().position(|volume| volume.look == look).expect("a volume names it");
            (format!("volumes[{index}].look"), look)
        })
        .collect()
}

/// `bytes` as the text of an atmosphere volume's look, a day whole or partial, as the stage will read it, keying
/// no `grade`: post blends two grades, which a day holds between two keys, so a volume's third would come and go
/// with a jump at its blend's edge (`GradeMix` keeps the two heaviest).
pub(crate) fn look_text(field: &str, bytes: Vec<u8>) -> Result<String, ZoneCookError> {
    let text = String::from_utf8(bytes)
        .map_err(|error| ZoneCookError::invalid(field, format!("it isn't UTF-8: {error}")))?;
    let look = TodTimeline::from_ron(&text)
        .map_err(|error| ZoneCookError::invalid(field, format!("it doesn't read as a day: {error}")))?;
    if let Some(key) = look.keys().iter().find(|key| key.grade.is_some()) {
        let problem = format!(
            "its key at {} keys `grade`, which a volume's look can't: post blends two grades, a day holds two \
             between its keys, and a third would jump in and out at the volume's edge",
            key.time
        );
        return Err(ZoneCookError::invalid(field, problem));
    }
    Ok(text)
}

/// `bytes` as a `rigs` document's text, as far as a cook can check.
fn rigs_text(bytes: Vec<u8>) -> Result<String, ZoneCookError> {
    let text = String::from_utf8(bytes)
        .map_err(|error| ZoneCookError::invalid("rigs", format!("it isn't UTF-8: {error}")))?;
    let found = sapphire_serialize::document::type_name(&text)
        .map_err(|error| ZoneCookError::invalid("rigs", format!("it doesn't read: {error}")))?;
    if found != RIG_LIBRARY {
        let problem = format!("it's a `{found}` document, not a `{RIG_LIBRARY}`");
        return Err(ZoneCookError::invalid("rigs", problem));
    }
    Ok(text)
}

/// `bytes` as the text of a weather plan's `states` (M6 W8a), checked as the runtime will read it, with every
/// state `plan` names one of the document's.
fn weather_text(bytes: Vec<u8>, plan: &ZoneWeatherPlan) -> Result<String, ZoneCookError> {
    let field = "weather_plan.states";
    let text = String::from_utf8(bytes)
        .map_err(|error| ZoneCookError::invalid(field, format!("it isn't UTF-8: {error}")))?;
    let states = WeatherDocument::from_ron(&text)
        .map_err(|error| ZoneCookError::invalid(field, format!("it doesn't read: {error}")))?;
    if let Some(missing) = plan.names().into_iter().find(|name| states.state(name).is_none()) {
        let problem = format!("the plan names `{missing}`, which isn't one of its states");
        return Err(ZoneCookError::invalid(field, problem));
    }
    // The schedule as a trip will build it, by the one rule that caps and rounds its hours.
    let slots = plan
        .schedule
        .iter()
        .map(|slot| {
            let choices =
                slot.states.iter().filter_map(|pick| Some((states.state(&pick.state)?, pick.weight)));
            (slot.from, choices.collect())
        })
        .collect();
    WeatherSchedule::new(plan.seed, slots, states.states().len())
        .map_err(|error| ZoneCookError::invalid(format!("weather_plan.{}", error.field), error.problem))?;
    Ok(text)
}

/// Whether `bytes`, the source of the material a zone's `sky` names, is a sky material's (M5 M6): another
/// family's would cook, and then draw nothing in the sky.
pub fn check_sky_material(bytes: &[u8]) -> Result<(), ZoneCookError> {
    let found = sapphire_serialize::document::type_name(&String::from_utf8_lossy(bytes))
        .map_err(|error| ZoneCookError::invalid("sky", format!("it doesn't read: {error}")))?;
    if found != SKY_MATERIAL {
        return Err(ZoneCookError::invalid("sky", format!("it's a `{found}`, not a `{SKY_MATERIAL}`")));
    }
    Ok(())
}

/// The cell `place` is, unless it's the backdrop.
fn cell_in(place: Place) -> Option<CellCoord> {
    match place {
        Place::Cell(cell) => Some(cell),
        Place::Backdrop => None,
    }
}

/// `bounds` under `at · orientation · scale`: the box around its corners, as an instance stands.
pub fn placed_bounds(bounds: Bounds, at: [f32; 3], orientation: Quat, scale: [f32; 3]) -> Bounds {
    let transform = placement_transform(at, orientation, scale);
    let corner = |index: usize| {
        let pick = |axis: usize| if index & (1 << axis) == 0 { bounds.min[axis] } else { bounds.max[axis] };
        transform.transform_point3(Vec3::new(pick(0), pick(1), pick(2)))
    };
    let (mut min, mut max) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for index in 0..8 {
        let corner = corner(index).to_array();
        min = std::array::from_fn(|axis| det::min(min[axis], corner[axis]));
        max = std::array::from_fn(|axis| det::max(max[axis], corner[axis]));
    }
    Bounds { min, max }
}

/// A zone's navmesh, as cooked bytes, from the `.scol` its document names, if it names one, and its terrain's
/// field, if it has one (M6 W12c): the colliders' triangles, then the terrain's, its no-navigation squares kept
/// off.
pub fn cook_navigation(
    plan: &ZonePlan,
    colliders: Option<&[u8]>,
    cache: Option<&Cache>,
) -> Result<Vec<u8>, ZoneCookError> {
    let document = plan.document();
    let navigation = document.navigation.as_ref().expect("only a document with `navigation` bakes");
    let spawners = document.spawners.iter().enumerate().map(|(index, spawner)| {
        let field = format!("spawners[{index}]");
        (Seed { field: field.clone(), position: spawner.position }, field)
    });
    // Where the player comes back to stands on ground enemies can walk to, or the cook refuses it.
    let checkpoints = document.checkpoints.iter().enumerate().map(|(index, checkpoint)| {
        let seed = Seed {
            field: format!("checkpoints[{index}] ({})", checkpoint.name),
            position: checkpoint.position,
        };
        (seed, format!("checkpoints[{index}]"))
    });
    let seeds = navigation.seeds.iter().enumerate().map(|(index, position)| {
        let field = format!("navigation.seeds[{index}]");
        (Seed { field: field.clone(), position: *position }, field)
    });
    let (seeds, fields): (Vec<Seed>, Vec<String>) = spawners.chain(checkpoints).chain(seeds).unzip();
    let (mut ground, heights) = match &plan.terrain {
        Some(terrain) => {
            let (ground, heights) = terrain.navigation_ground()?;
            (ground, Some(Arc::new(heights) as Arc<dyn sapphire_nav::GroundHeights>))
        }
        None => (nav::Ground::default(), None),
    };
    if let Some(bytes) = colliders {
        let set = sapphire_colliders::ColliderSet::from_cooked(bytes)
            .map_err(|error| ZoneCookError::Navigation(error.into()))?;
        ground.solids = nav::colliders_to_triangles(&set, nav::solid_groups());
    }
    let area = (navigation.min, navigation.max);
    let (baked, _, off_mesh) = nav::bake_ground(&ground, heights.clone(), area, &seeds, &BakeSettings::CHARACTER, cache)
        .map_err(|error| match error {
            // Ground past the rows every bake has (`nav::ROWS`) is the zone's to fix, so its field says so.
            NavBakeError::OutOfRows { y, low, high } => ZoneCookError::from(ZoneError::Invalid {
                field: "navigation".to_owned(),
                problem: format!(
                    "ground in its area stands at {y} m, past the {low} to {high} m a navmesh bakes: the terrain's \
                     heights and the colliders there must lie within it"
                ),
            }),
            error => ZoneCookError::Navigation(error),
        })?;
    // Each seed off the mesh, on its own field: what the bake floods from is checked first, as it always was.
    let mut unplaced: Vec<UnplacedPoint> = off_mesh
        .into_iter()
        .map(|seed| {
            let at = seeds.iter().position(|each| each.field == seed.field).expect("a seed it was given");
            let position = seed.position;
            let error = ZoneCookError::Navigation(NavBakeError::OffMesh { field: seed.field, position });
            UnplacedPoint { field: fields[at].clone(), position, error }
        })
        .collect();
    // With no seed on it, nothing is kept, and there's nothing to hold a patrol to.
    if baked.mesh.polygon_count() == 0 {
        Unplaced::refuse(std::mem::take(&mut unplaced))?;
    }
    let cooked = baked.mesh.to_cooked().map_err(|error| ZoneCookError::Navigation(error.into()))?;
    // A terrain zone's navmesh grows with its cells; half the phones' pool, so two fit across a zone change. A
    // zone refused for its seeds is refused for them alone: its pruned navmesh isn't the one it would have.
    if unplaced.is_empty() {
        terrain::hold_navigation_to_budget(cooked.len())?;
    }
    let mesh = NavMesh::read(&cooked).map_err(|error| ZoneCookError::Navigation(error.into()))?;
    let mut graph = NavGraph::new(mesh);
    if let Some(heights) = heights {
        graph = graph.with_ground_heights(heights);
    }
    unplaced.extend(check_patrols(document, &graph));
    Unplaced::refuse(unplaced)?;
    Ok(cooked.into_vec())
}

/// Switching two spawners' patrols can leave the same splines in the navigation key.
/// Check the approaches on every cook, even when the mesh came from the cache.
pub(crate) fn patrol_warning(plan: &ZonePlan, bytes: &[u8]) -> Result<Option<String>, ZoneCookError> {
    let mut aligned = sapphire_serialize::cooked::AlignedVec::<16>::with_capacity(bytes.len());
    aligned.extend_from_slice(bytes);
    let mesh = NavMesh::read(&aligned).map_err(|error| ZoneCookError::Navigation(error.into()))?;
    let mut graph = NavGraph::new(mesh);
    if let Some(terrain) = &plan.terrain {
        graph = graph.with_ground_heights(Arc::new(terrain::FieldHeights(terrain.field()?)));
    }
    let document = plan.document();
    let mut search = PathSearch::new(&graph, u32::MAX);
    let mut warnings = Vec::new();
    for (index, spawner) in document.spawners.iter().enumerate() {
        let Some(name) = &spawner.patrol else { continue };
        let Some(spline) = document.splines.iter().find(|spline| spline.name == *name) else { continue };
        // Match gameplay's Patrols::start, including its first-in-spline tie break.
        let start = Vec3::from_array(spawner.position);
        let distance = |point: &[f32; 3]| {
            let (x, z) = (point[0] - start.x, point[2] - start.z);
            x * x + z * z
        };
        let nearest = spline.points.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)));
        let Some(goal) = nearest else { continue };
        // The bake already checks the locations and the walk between the spline's points.
        if let Some(from) = graph.locate(start, Reach::CHARACTER)
            && let Some(to) = graph.locate(Vec3::from_array(*goal), Reach::CHARACTER)
            && search.find(&graph, from, to, &mut []).end == RouteEnd::Unreachable
        {
            warnings.push(format!(
                "spawners[{index}].patrol (`{}`) cannot reach spline `{name}` at {goal:?}",
                spawner.name
            ));
        }
    }
    Ok((!warnings.is_empty()).then(|| warnings.join("; ")))
}

/// Each patrol point not on `graph`, or with no way to it from the one before: what a document can't say for
/// itself, so a walker can't be sent somewhere it would stand and stare. Every one, in order (M6 T11): a point
/// after one off the mesh is held to a way from the last point that is on it, so one cook names both.
fn check_patrols(document: &ZoneDocument, graph: &NavGraph) -> Vec<UnplacedPoint> {
    let mut search = PathSearch::new(graph, graph.polygon_count() as u32);
    let mut corridor = [0; 1];
    let mut refused = Vec::new();
    for (index, spline) in document.patrols() {
        // The last point on the mesh, and whether a point off it came since.
        let (mut last, mut skipped) = (None, false);
        for (point, place) in spline.points.iter().enumerate() {
            let field = format!("splines[{index}].points[{point}]");
            let mut refuse = |problem: String| {
                let error = ZoneCookError::invalid(field.clone(), problem);
                refused.push(UnplacedPoint { field: field.clone(), position: *place, error });
            };
            let Some(here) = graph.locate(Vec3::from_array(*place), Reach::CHARACTER) else {
                refuse(format!("{place:?} isn't on the navmesh"));
                skipped = true;
                continue;
            };
            if let Some(last) = last
                && search.find(graph, last, here, &mut corridor).end != RouteEnd::Reached
            {
                let from =
                    if skipped { "the last point before it on the navmesh" } else { "the point before" };
                refuse(format!("{place:?} has no way to it from {from}"));
            }
            (last, skipped) = (Some(here), false);
        }
    }
    refused
}

/// A place's mesh, as a zone's cook reads it.
pub struct CookedPlace {
    pub place: Place,
    pub id: AssetId,
    pub bounds: Bounds,
}

/// Cooks a zone document on `cook`, from what its places' and its instances' meshes turned out to be, its rivers'
/// readings ([`ZonePlan::cook_rivers`]) and its terrain's tiles: the bytes of its `.szone`, read back through the runtime's checks.
#[expect(
    clippy::too_many_arguments,
    reason = "a plan, what its parts turned out to be, and the cook's reads"
)]
pub fn cook(
    plan: &ZonePlan,
    zone: &Path,
    places: Vec<CookedPlace>,
    instance_bounds: Vec<Bounds>,
    exit_packs: Vec<String>,
    rivers: BTreeMap<String, sapphire_zone::CookedRiver>,
    cook: Cook,
    files: &Sources,
) -> Result<Vec<u8>, ZoneCookError> {
    let document = plan.document();
    for warning in document.warnings() {
        eprintln!("warning: {}: {warning}", zone.display());
    }
    let proxies =
        plan.proxy_cells().into_iter().map(|cell| (Place::Cell(cell), plan.proxy_id(cell))).collect();
    let instances = document
        .instances
        .iter()
        .zip(instance_bounds)
        .map(|(instance, bounds)| placed_bounds(bounds, instance.at, instance.orientation(), instance.scale))
        .collect();
    let day = document
        .day
        .as_deref()
        .map(|day| read_document(zone, "day", day, files).and_then(|(_, bytes)| day_text(bytes)))
        .transpose()?;
    let rigs = document
        .rigs
        .as_deref()
        .map(|rigs| read_document(zone, "rigs", rigs, files).and_then(|(_, bytes)| rigs_text(bytes)))
        .transpose()?;
    let weather = document
        .weather_plan
        .as_ref()
        .map(|weather| {
            read_document(zone, "weather_plan.states", &weather.states, files)
                .and_then(|(_, bytes)| weather_text(bytes, weather))
        })
        .transpose()?;
    let volume_looks = volume_looks(zone, document, files)?;
    let meshes = places.into_iter().map(|place| (place.place, (place.id, place.bounds))).collect();
    let navigation = plan.navigation_id();
    let reflections = plan.reflections_id();
    let foliage = plan.cooked_foliage();
    let joined_colliders = plan.trunks_id();
    let far_trees = plan.far_trees_id();
    let geometry = ZoneGeometry {
        meshes,
        instances,
        prop_kinds: props::kinds(zone, document, files)?,
        day,
        rigs,
        weather,
        navigation,
        exit_packs,
        reflections,
        foliage,
        far_trees,
        volume_looks,
        ambience: plan.ambience.iter().map(|file| file.ambience.clone()).collect(),
        joined_colliders,
        water: plan.cooked_water(),
        rivers,
        terrain: plan.terrain.as_ref().map(|terrain| terrain.cook_halves(plan.id, cook)).transpose()?,
        terrain_layers: plan.terrain.as_ref().map_or_else(Vec::new, |terrain| terrain.layer_names().to_vec()),
        proxies,
        shelter: plan.cooked_shelter(cook),
    };
    let cooked = document.cook(geometry)?;
    if let Some(terrain) = &plan.terrain {
        let simulation =
            sapphire_serialize::rkyv::to_bytes::<sapphire_serialize::rkyv::rancor::Error>(&cooked.simulation)
                .map_or(usize::MAX, |bytes| bytes.len());
        terrain.hold_to_budget(simulation)?;
    }
    let cooked = cooked.to_cooked()?;
    Zone::read(&cooked)?;
    Ok(cooked.into_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_welding_ignores_zero_signs_but_keeps_distinct_normals() {
        let a = Vertex {
            position: [0.0, 2.0, 0.0],
            normal: [0.0, 1.0, 0.0],
            outline_normal: [0.0, 1.0, 0.0],
            uv: [1.0, 1.0],
            color: [255; 3],
            flags: VertexFlags::NONE,
        };
        let b = Vertex { position: [-0.0, 2.0, 0.0], normal: [0.0, 1.0, -0.0], uv: [0.0; 2], ..a };
        let c = Vertex { normal: [0.0, -1.0, 0.0], ..b };
        let mut merged = Merged { vertices: vec![a, b, c], indices: vec![0, 1, 2] };
        merged.weld_at([0.5; 2]);
        assert_eq!(merged.indices, [0, 0, 1]);
        assert!(merged.vertices.iter().all(|vertex| vertex.uv == [0.5; 2]));
    }

    /// A layer named in another case than its file's is refused, wherever the file system would read it (M6 T8b):
    /// on one that ignores case it reads and is refused by its name, and on one that doesn't it isn't there.
    #[test]
    fn a_layer_named_in_another_case_is_refused() {
        let dir = std::env::temp_dir().join(format!("sapphire-t8b-case-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("made");
        let layer = r#"(type: "sapphire::zone::ZoneLayer", version: 1, data: ())"#;
        std::fs::write(dir.join("dressing.zonelayer.ron"), layer).expect("written");
        let zone = r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0),
            layers: ["Dressing.zonelayer.ron"]))"#;
        let path = dir.join("square.zone.ron");
        let refused = read_whole(&path, zone.as_bytes(), &dir, None).expect_err("another case");
        let said = refused.to_string();
        assert!(said.contains("`layers[0]`"), "{said}");
        let as_written = zone.replace("Dressing", "dressing");
        assert!(read_whole(&path, as_written.as_bytes(), &dir, None).is_ok(), "as its file is");
        // A directory on the way in another case, too.
        std::fs::create_dir_all(dir.join("rooms")).expect("made");
        std::fs::write(dir.join("rooms/dressing.zonelayer.ron"), layer).expect("written");
        let in_directory = zone.replace("Dressing.zonelayer.ron", "Rooms/dressing.zonelayer.ron");
        let refused = read_whole(&path, in_directory.as_bytes(), &dir, None).expect_err("a directory's case");
        let said = refused.to_string();
        assert!(said.contains("`layers[0]`"), "{said}");
        let as_written = zone.replace("Dressing.zonelayer.ron", "rooms/dressing.zonelayer.ron");
        assert!(read_whole(&path, as_written.as_bytes(), &dir, None).is_ok(), "as the directory is");
        std::fs::remove_dir_all(&dir).expect("cleaned");
    }

    /// A refusal after the merge (M6 T8b review) names the layer that holds the entry, by its own index there; one of
    /// the zone's own entries, or of a field no layer adds to, stays the zone's.
    #[test]
    fn a_refusal_of_a_layers_entry_names_the_layer() {
        let layer = |named: &str, counts: [usize; 3]| LayerRead {
            named: named.to_owned(),
            path: PathBuf::from(format!("z/{named}")),
            hash: blake3::hash(named.as_bytes()),
            counts,
        };
        let origins = Origins {
            own: [2, 0, 1],
            layers: vec![layer("a.zonelayer.ron", [3, 1, 0]), layer("b.zonelayer.ron", [2, 0, 4])],
        };
        let place = |field: &str| match origins.origin(ZoneCookError::invalid(field, "wrong")) {
            ZoneCookError::Layer { named, path, source } => match *source {
                ZoneCookError::Zone(ZoneError::Invalid { field, .. }) => {
                    assert_eq!(path, PathBuf::from(format!("z/{named}")));
                    Some((named, field))
                }
                other => panic!("{other}"),
            },
            ZoneCookError::Zone(ZoneError::Invalid { field: kept, .. }) => {
                assert_eq!(kept, field, "the zone's own, as it was");
                None
            }
            other => panic!("{other}"),
        };
        let at = |named: &str, field: &str| Some((named.to_owned(), field.to_owned()));
        assert_eq!(place("placements[1].prefab"), None);
        assert_eq!(place("placements[4].colliders[0]"), at("a.zonelayer.ron", "placements[2].colliders[0]"));
        assert_eq!(place("placements[5]"), at("b.zonelayer.ron", "placements[0]"));
        assert_eq!(place("instances[0].mesh"), at("a.zonelayer.ron", "instances[0].mesh"));
        assert_eq!(place("lights[2]"), at("b.zonelayer.ron", "lights[1]"));
        assert_eq!(place("lights[9]"), None, "past every layer's");
        assert_eq!(place("spawners[0]"), None, "a list no layer adds to");
    }

    #[test]
    fn keys_and_meshes_share_one_water_sizing_per_target() {
        let document = ZoneDocument::from_ron(r#"(type:"sapphire::zone::ZoneDocument",version:1,data:(
            grid: (cell_size: 16.0), water:[
            (name:"pond",shape:Lake(outline:[(0.0,0.0),(4.0,0.0),(4.0,4.0),(0.0,4.0)],height:1.0)),
            (name:"brook",shape:River(points:[(at:(6.0,1.0,0.0),width:2.0,speed:1.0),(at:(6.0,0.0,4.0),width:2.0,speed:1.0)])),
            (name:"river",shape:River(points:[(at:(12.0,2.0,0.0),width:2.0,speed:1.0),(at:(12.0,0.0,4.0),width:2.0,speed:1.0)])),
            (name:"sea",shape:Ocean(height:-1.0))
        ]))"#).expect("water");
        let whole = WholeZone { document, origins: Origins::default() };
        let plan = ZonePlan::new(
            AssetId::from_bytes([3; 16]),
            whole,
            &HashMap::new(),
            &HashMap::new(),
            &Sources::default(),
        )
        .expect("plan");
        for cook in Cook::ALL {
            let sizes = water::sizes(&plan.document.water, cook).expect("sizes");
            let room = water::sea_room(&plan.document.water, cook).expect("sea");
            water::SIZINGS.with(|count| count.set(0));
            for (id, size) in plan.water_bodies().zip(sizes) {
                let (_, body) = plan.water_body(id);
                let ground = water::WaterGround::NONE;
                let (recipe, mesh) = match size {
                    Some(size) => (
                        water::recipe(body, Some(size), None),
                        water::cook(body, ground, size).expect("inland"),
                    ),
                    None => {
                        (water::sea_recipe(body, cook, room, None), water::cook_sea(body, ground, cook, room))
                    }
                };
                assert_eq!(recipe, plan.water_recipe(id, cook).expect("same recipe"));
                assert_eq!(
                    mesh.to_cooked().expect("bytes").into_vec(),
                    plan.cook_water(id, cook, None).expect("same mesh")
                );
            }
            assert_eq!(water::SIZINGS.with(std::cell::Cell::get), 1);
        }
    }

    /// Z3 1c: a plan whose only state lays frost and lets nothing fall (the presets' `mist`) plans shelter for
    /// its cells, so the cover's frost keeps out from under its roofs, as a plan that rains does; a plan of
    /// clear weather alone plans none.
    #[test]
    fn a_plan_that_covers_and_never_falls_plans_shelter() {
        let dir = std::env::temp_dir().join(format!("sapphire-z3-shelter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("made");
        let presets = include_str!("../../../content/weather/presets.weather.ron");
        std::fs::write(dir.join("hut.weather.ron"), presets).expect("written");
        let planned = |state: &str| {
            let zone = format!(
                r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0),
                lights: [(id: "light-0", position: (4.0, 2.5, 6.0), color: (1.0, 0.7, 0.4), intensity: 6.0, range: 8.0, at_night: false)],
                weather_plan: (states: "hut.weather.ron", schedule: [(from: 0.0, states: [(state: "{state}")])])))"#
            );
            let path = dir.join("hut.zone.ron");
            let whole = read_whole(&path, zone.as_bytes(), &dir, None).expect("it reads");
            let id = AssetId::from_bytes([3; 16]);
            let files = Sources::default();
            let mut plan =
                ZonePlan::new(id, whole, &HashMap::new(), &HashMap::new(), &files).expect("it plans");
            plan.plan_shelter(&path, &files).expect("its shelter plans");
            plan.shelter_cells().to_vec()
        };
        assert!(!planned("rain").is_empty(), "rain falls");
        assert!(!planned("mist").is_empty(), "mist frosts");
        assert!(planned("clear").is_empty(), "clear weather lays nothing");
        std::fs::remove_dir_all(&dir).expect("cleaned");
    }

    /// A zone's day must be one a stage can take (Z3 review F4): it reads, and keys every group a stage's day
    /// must, as the look-dev day does; a key with none reads, and is refused.
    #[test]
    fn a_zones_day_must_be_complete() {
        let lookdev = include_str!("../../../content/lookdev/lookdev_day.ron");
        assert_eq!(day_text(lookdev.as_bytes().to_vec()).expect("a complete day"), lookdev);
        let bare = r#"(type: "sapphire::world::TodTimeline", version: 1, data: (keys: [(time: 12.0)]))"#;
        assert!(TodTimeline::from_ron(bare).is_ok(), "it reads");
        let error = day_text(bare.as_bytes().to_vec()).expect_err("it keys nothing").to_string();
        assert!(error.contains("every group"), "{error}");
    }

    /// A parse kept in the cache is checked as one just made is, since a check added after it was kept bumps
    /// no stage: one that fails isn't taken for the document, which is parsed again.
    #[test]
    fn a_kept_parse_that_fails_a_check_is_parsed_again() {
        let scratch = crate::test_util::TempDir::new("zone_parse_kept");
        let cache = Cache::new(scratch.path());
        let bytes = br#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0)))"#;
        let document = parse_document(bytes, blake3::hash(bytes), Some(&cache)).expect("a good document");
        assert_eq!(
            parse_document(bytes, blake3::hash(bytes), Some(&cache)).expect("from the cache"),
            document
        );

        let mut refused = document.clone();
        refused.grid.cell_size = 0.0;
        assert!(refused.check().is_err(), "a cell of 0 m isn't a grid");
        let key = CacheKey::parsed(&blake3::hash(bytes), IMPORTER);
        cache.put(&key, &serde_json::to_vec(&refused).unwrap()).unwrap();
        assert_eq!(parse_document(bytes, blake3::hash(bytes), Some(&cache)).expect("parsed again"), document);
        assert_eq!(parse_document(bytes, blake3::hash(bytes), Some(&cache)).expect("kept again"), document);
    }

    /// A zone document replaced by another of the same size and modification time, which its stat can't tell
    /// apart, is parsed for what it now holds: the parse kept for the old bytes isn't served for the new ones,
    /// nor is the new parse kept under the old bytes' hash (M6 C11's review).
    #[test]
    fn a_document_replaced_keeping_its_stat_is_parsed_for_what_it_holds() {
        let scratch = crate::test_util::TempDir::new("zone_parse_same_stat");
        let (cache, path) = (Cache::new(scratch.path().join("cache")), scratch.path().join("zone.ron"));
        let stats = Arc::new(crate::cache::StatCache::open(&scratch.path().join("stats"), u64::MAX));
        let save = |cell: &str| {
            let text = format!(
                r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: {cell})))"#
            );
            std::fs::write(&path, text).unwrap();
            let long_ago = std::time::UNIX_EPOCH + std::time::Duration::new(1_000_000, 9);
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(long_ago).unwrap();
        };
        let parsed = |hash: &blake3::Hash| {
            let kept = cache.get(&CacheKey::parsed(hash, IMPORTER)).unwrap().expect("a kept parse");
            serde_json::from_slice::<ZoneDocument>(&kept).unwrap().grid.cell_size
        };

        save("32.0");
        let files = Sources::new(&stats);
        let (bytes, old) = read_hashed(&path, &files).unwrap();
        assert_eq!(files.hash(&path).unwrap(), Some(old), "known by its stat");
        let whole = read_whole_as(&path, &bytes, old, scratch.path(), Some(&cache), &files).unwrap();
        assert_eq!(whole.document.grid.cell_size, 32.0);

        save("64.0");
        assert_eq!(files.hash(&path).unwrap(), Some(old), "which can't see the replacement");
        let refused = read_hashed(&path, &files).expect_err("the cook that hashed the old one");
        let refused = crate::refusal::chain(&refused);
        assert!(refused.contains("cook again"), "{refused}");
        assert_eq!(files.changed(), Some(path.as_path()));
        // The next cook.
        let files = Sources::new(&stats);
        let (bytes, new) = read_hashed(&path, &files).unwrap();
        assert_eq!(new, blake3::hash(&bytes), "but a read is hashed");
        let whole = read_whole_as(&path, &bytes, new, scratch.path(), Some(&cache), &files).unwrap();
        assert_eq!(whole.document.grid.cell_size, 64.0);
        assert_eq!((parsed(&old), parsed(&new)), (32.0, 64.0));
    }

    #[test]
    fn a_prefabs_geometry_is_cached_separately_for_each_detail() {
        let document = br##"(
            type: "sapphire::pipeline::Assembly", version: 1,
            data: (kits: {}, slots: [(name: "stone")], surfaces: [],
                   place: [(shape: Some(Column(())), slot: Some("stone"))]),
        )"##;
        for order in [[Detail::Full, Detail::Light], [Detail::Light, Detail::Full]] {
            let prefab = Prefab {
                path: PathBuf::from("prefab.assembly.ron"),
                hash: blake3::hash(document),
                document_bytes: document.len() as u64,
                assembly: assembly::read(document).unwrap(),
                bindings: BTreeMap::new(),
                files: Sources::default(),
                geometry: Mutex::new([None, None]),
            };
            let first = prefab.geometry(order[0]).unwrap();
            let second = prefab.geometry(order[1]).unwrap();
            assert!(!Arc::ptr_eq(&first, &second));
            assert_ne!(first.vertices.len(), second.vertices.len());
            assert!(Arc::ptr_eq(&first, &prefab.geometry(order[0]).unwrap()));
            assert!(Arc::ptr_eq(&second, &prefab.geometry(order[1]).unwrap()));
        }
    }
}
