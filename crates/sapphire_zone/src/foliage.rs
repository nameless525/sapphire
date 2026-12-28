//! Foliage as a field (M6 G1a, m6-plan §3 "Foliage as a field"): the `.foliage.ron` document that says what
//! grows where, the cooked kinds (`.sfoliage`) and the per-cell scatter sets (`.sscatter`) a cook places from it.
//!
//! ```ron
//! (
//!     type: "sapphire::zone::FoliageDocument",
//!     version: 5,
//!     data: (
//!         // What grows: a species the tree generator grows, at one age, or a ground-cover model, each a
//!         // mesh by its sidecar's ID.
//!         kinds: [
//!             (name: "oak", model: Tree("2b0f0d43-6d4e-4b59-9b1f-5f3c6f0b8e21"), trunk: Some((radius: 0.3, height: 4.0)),
//!              shed: Some((effect: "falling_leaf", per_second: 0.4, burst: 6))),
//!             // A kind may name one of its model's foliage materials' palettes (M6 G4b): its plants' tints.
//!             (name: "fern", model: Cover("8f5a7c1e-0c3d-4e1b-a2f6-3d9e4b7c5a10"), palette: Some("autumn")),
//!             (name: "clump", model: Cover("4c1d9e2a-7b3f-4a8e-9d6c-2e5f8a1b3c47")),
//!             (name: "ivy", model: Cover("6e3b8d1f-2a4c-4f7e-8b9d-1c5a7e3f9b20")),
//!         ],
//!         // Where it may grow: named outlines on the ground, in metres in X and Z.
//!         layers: [(name: "wood", outlines: [[(-40.0, -40.0), (40.0, -40.0), (40.0, 40.0), (-40.0, 40.0)]])],
//!         // How it grows, in order: a rule may keep away from what an earlier one placed.
//!         rules: [
//!             (name: "oaks", kind: "oak", on: ["wood"], per_100m2: 1.5, spacing: 4.0,
//!              slope_degrees: (0.0, 30.0), cluster: Some((scale: 24.0, contrast: 0.6)), scale: (0.8, 1.3)),
//!             (name: "ferns", kind: "fern", on: ["wood"], per_100m2: 20.0, spacing: 1.0,
//!              avoid: [Kinds(kinds: ["oak"], distance: 1.5), Area(position: (0.0, 0.0, 0.0), shape: Sphere(radius: 6.0))]),
//!             // Off the zone's path, out of its buildings and back from its water.
//!             (name: "birches", kind: "oak", on: ["wood"], per_100m2: 0.5, spacing: 3.0,
//!              avoid: [Splines(names: ["path"], distance: 2.0), Placements(distance: 1.0), Water(distance: 3.0)]),
//!         ],
//!         // Grass: dense clumps by the square metre, placed about the camera at run time, of a kind no rule places.
//!         grass: [(name: "floor", kind: "clump", on: ["wood"], per_m2: 2.0, avoid: [Kinds(kinds: ["oak"], distance: 0.6)])],
//!         // Vines a wall stroke hung on a steep face, each where it hangs and which way the face looks (M6 G10).
//!         walls: [(name: "gate ivy", kind: "ivy", vines: [(position: (12.0, 4.0, -3.0), yaw: 64)])],
//!     ),
//! )
//! ```
//!
//! # Palettes
//!
//! A foliage material holds up to four named palettes of up to eight tints (`FoliageMaterial::palettes`, M6
//! G4b), and a kind may name one ([`FoliageKind::palette`]): a pure function of the zone and the kind, never
//! blended. Each plant's tint byte (its instance's bits 16 to 23, placement's hash) picks one of the palette's
//! tints, `byte × count / 256`, multiplied into its albedo; a kind naming none takes each material's first.
//! The cook resolves the name for each material its model draws with, by its slot: at least one must hold it,
//! and each that does draws it wherever it stands among its own palettes ([`CookedFoliageKind::palettes`]); a
//! material without it (a trunk's bark, say) draws with its first.
//!
//! # Walls
//!
//! A wall stroke (M6 G10, [`wall`]) hangs vines on a steep face, a cliff's or a wall's, where no rule places: the
//! editor walks a brush across the face, and the vines it finds room for are written into the document's
//! `walls` as points, each an ID of its own. The cook adds each to the set of the cell it hangs in, after the
//! rules and the stroke tiles, which never thin a vine. A wall's kind is its own, which no rule or grass places:
//! the cook marks a hung kind a vine, every plant of it. The vines stay where they were painted, whatever the
//! faces do after: a face that moves is painted again.
//!
//! A zone names one by its `foliage` field, and its cook places it into a scatter set for each cell its layers
//! reach, in the zone's presentation half. Plants stand on the zone's static colliders, so a zone with foliage
//! names `colliders`. The one thing of it the simulation reads is its trunks (below): a zone whose foliage has
//! none keeps the digest it had without foliage.
//!
//! # Trunks
//!
//! A tree kind may have a [`Trunk`], a capsule's radius and height at scale 1 (M6 G1b). The cook joins one
//! capsule a tree to the zone's static colliders (`sapphire_pipeline::zone::trunks`), in the `World` group, so a
//! body walks round it and the navmesh is baked round it; nothing else of the field collides. A trunk is
//! [`Trunk::capsule`] of its instance: upright, from its radius under the root (so it meets the ground on any
//! slope a tree may stand on) to its height over it, both times the instance's scale, a product of `f32`s and
//! `det`'s `exp2`. Its collider is named by its plant's stable ID ([`trunk_name`]).
//!
//! # Keeping off the zone
//!
//! A rule's [`Avoid`] can name what of the zone a plant keeps away from, across the ground: its splines (each
//! the uniform Catmull-Rom through its points, sampled), its placements' footprints (each piece's box in its
//! prefab's space, turned as placed), its mesh instances' (each cooked mesh's bounds, oriented as placed, but
//! a terrain tile's stand-in: M6 G2c) and its water bodies (a lake's outline, a river's banks, an ocean's
//! shore by the ground round a root). Placements and instances in the backdrop are left out: the backdrop
//! stands in no cell, so no cell's set reads it, and plants kept off a backdrop rock are kept off it by an
//! [`Avoid::Area`] or by where their layers run (M6 W22b). The cook gives placement these as
//! [`Surroundings`], made from the zone ([`Surroundings::new`]), so whether a plant stands is still a pure
//! function of the document, the ground and the zone, decided at cook time.
//!
//! # Shedding
//!
//! A tree kind may [`Shed`]: an effect of the world's library by name, falling from its canopy at a rate a second a
//! chunk of its plants, and a burst of them when a blow lands in its crown (M6 G5). It's presentation alone, cooked
//! beside the kind and read by `sapphire_world::shed`; no zone's digest reads it.
//!
//! # Placing
//!
//! [`place_rules`] and [`place_grass`] are pure functions of the document, the ground and a region, on the
//! deterministic maths ([`place`]'s docs have how): every candidate is keyed by the lattice square of world
//! space it comes from, so a cell, a chunk, a thread or a cut of the grid at another size can't move a plant
//! or change its ID. A cook calls [`place_rules`] for each cell ([`scatter_set`]); grass is placed at run time,
//! in chunks about the camera ([`ring`], M6 W15a), and never cooked, so a zone's grass is placed once.
//!
//! # Far trees
//!
//! A zone whose foliage has a kind with an impostor atlas (M6 W16) cooks its far trees (M6 W16c,
//! [`ScatterSet::far_trees`]): every tree of those kinds its cells' sets place, the same bytes and IDs, in one set
//! of its own, a sub-asset of the zone ([`FAR_TREES_PART`]) that the zone names
//! ([`ZonePresentation::far_trees`](crate::ZonePresentation::far_trees)) and holds for as long as it's on stage. It's
//! made from the cooked sets, never placed again, so it can't disagree with them, and nothing of it joins the
//! zone's colliders: a trunk is its cell's set's alone. A renderer draws a cell's far trees, as impostors, where it
//! holds no set of that cell (`sapphire_world::field`).
//!
//! # Stable IDs
//!
//! Each instance has a 64-bit ID, a hash of its rule's name and its lattice square: an edit elsewhere in the
//! document, a reseed, or another rule's addition leaves it alone, so a stroke (G7) can erase a plant by its ID
//! and a collider (G1b) can name the trunk it stands for. Renaming a rule is a new rule. IDs are unique within
//! a set: one rule's are a bijection of its lattice squares (SplitMix64's finalizer is one), and two rules'
//! meet by a 2⁻⁶⁴ chance a pair, which the cook refuses rather than write. 32 bits would not do: a dense 64 m
//! cell of grass would expect about half a match. The IDs sit beside the instances, never uploaded, so the
//! instance stays 16 bytes.
//!
//! # The instance
//!
//! [`ScatterInstance`] is 16 bytes, what the GPU reads per plant (G2a): its root's position as three `f32`s in
//! the zone's space, at full precision so a root sits on the ground it was cast to, and one `u32` packing yaw
//! (8 bits, 1.4° steps, more than a plant shows), scale (8 bits, a geometric step of 0.54% from 0.5 to 2),
//! tint (8 bits, chosen now for G4's palettes) and a tree's impostor sink (8 bits, M6 W16d, [`sink`]; zero for any
//! other plant).
//! The ID stays beside it in the set, never uploaded: what draws needs no identity, and what edits needs no
//! GPU.

pub mod edit;
mod keep;
pub mod place;
pub mod ring;
#[cfg(test)]
mod ring_tests;
pub mod sink;
#[cfg(test)]
mod stroke_tests;
#[cfg(test)]
mod tests;
pub mod wall;
#[cfg(test)]
mod wall_tests;

use std::collections::{BTreeMap, BTreeSet};

use bevy_reflect::{Reflect, TypePath};
use sapphire_core::Name;
use sapphire_reflect::{Decoder, VersionError, Versioned};
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;
use serde::{Deserialize, Serialize};

pub use edit::{StrokeTile, StrokeTileEntry};
pub use keep::{Footprint, Surroundings};
pub use place::{
    Cover, Ground, GroundPoint, NoCover, Placed, Region, grass_reach, place_grass, place_rules, scatter_set,
};
pub use ring::{MAX_CHUNK_CLUMPS, TileCover, chunk_region, place_grass_chunk, terrain_point};
pub use wall::{WallStroke, WallVine};

use crate::document::{ZoneError, check_finite, check_name, check_names, check_position};
use crate::grid::{CellCoord, Grid, MAX_COORDINATE};
use crate::shape::ZoneShape;

/// Conventional file extension for a cooked foliage document's kinds.
pub const FOLIAGE_EXTENSION: &str = "sfoliage";
/// Conventional file extension for a cell's cooked scatter set.
pub const SCATTER_EXTENSION: &str = "sscatter";

/// The most kinds a document may hold.
pub const MAX_KINDS: usize = 256;
/// The most kinds a document may draw as impostors past their last level (M6 W16): spec §3.4's 6 impostor kinds
/// a zone, whose atlases fill its memory row (64 MiB on the desktop cook, 16 on the phones').
pub const MAX_IMPOSTOR_KINDS: usize = 6;
/// The most layers, rules or grass rules a document may hold, each.
pub const MAX_RULES: usize = 256;
/// The most points an outline may hold.
pub const MAX_OUTLINE_POINTS: usize = 4096;
/// The most outlines a layer may hold.
pub const MAX_OUTLINES: usize = 256;
/// The closest a rule's plants may stand, in metres: below it a rule is grass.
pub const MIN_SPACING: f32 = 0.25;
/// The densest grass may grow, in clumps a square metre.
pub const MAX_GRASS_PER_M2: f32 = 64.0;
/// The farthest a plant may keep away from another kind, in metres.
pub const MAX_AVOID_DISTANCE: f32 = 64.0;
/// The most cells a zone's foliage may reach.
pub const MAX_CELLS: usize = 1 << 16;
/// The most instances a cell's set may hold: 4 MiB of them.
pub const MAX_SET_INSTANCES: usize = 1 << 18;
/// A chunk's side, in metres: the grain a renderer culls a set's instances by (G2a), in world space so a
/// cell of any size holds whole chunks.
pub const CHUNK_SIZE: f32 = 16.0;
/// The smallest scale an instance can hold.
pub const MIN_SCALE: f32 = 0.5;
/// The largest scale an instance can hold.
pub const MAX_SCALE: f32 = 2.0;
/// The thinnest trunk, in metres, at scale 1.
pub const MIN_TRUNK_RADIUS: f32 = 0.05;
/// The thickest trunk, in metres, at scale 1.
pub const MAX_TRUNK_RADIUS: f32 = 4.0;
/// The tallest trunk, in metres, at scale 1.
pub const MAX_TRUNK_HEIGHT: f32 = 64.0;
/// The most a kind sheds a second from a chunk of its plants ([`Shed::per_second`]).
pub const MAX_SHED_PER_SECOND: f32 = 16.0;
/// The most a blow in a kind's canopy shakes loose ([`Shed::burst`]): the most leaves any tier keeps falling.
pub const MAX_SHED_BURST: u32 = 48;

/// The most palettes a foliage material holds (M6 G4b), `sapphire_assets::material::MAX_PALETTES`, which the
/// pipeline's tests hold this to: a cooked kind's palette is an index below it.
pub const MAX_PALETTES: usize = 4;

/// The material slots of a kind's model whose palettes it resolves (M6 G4b): two bits each in
/// [`CookedFoliageKind::palettes`]; a slot past them draws its first.
pub const PALETTE_SLOTS: usize = 16;

/// A foliage document (see the [module docs](self)).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct FoliageDocument {
    pub kinds: Vec<FoliageKind>,
    #[serde(default)]
    pub layers: Vec<FoliageLayer>,
    /// Placed in order, so a rule may keep away from what an earlier rule placed.
    #[serde(default)]
    pub rules: Vec<FoliageRule>,
    /// Placed after every rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grass: Vec<GrassRule>,
    /// Its strokes, a tile a cell by the tile's sidecar ID ([`edit`]): applied after every rule and grass. A
    /// version 1 document has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<StrokeTileEntry>,
    /// Its wall strokes ([`wall`], M6 G10): vines hung on steep faces, placed after everything else. A document
    /// before version 4 has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub walls: Vec<WallStroke>,
}

impl Versioned for FoliageDocument {
    /// 1: M6 G1a. 2: `strokes` (M6 G7). 3: a kind's `shed` (M6 G5). 4: `walls` (M6 G10). 5: a kind's `palette`
    /// (M6 G4b).
    const VERSION: u32 = 5;

    /// A version 1 document is one with no strokes, one of 1 or 2 has no kind that sheds, one of 1 to 3 has no
    /// walls, and one of 1 to 4 has no kind naming a palette, which they can't name.
    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        match version {
            1..=4 => data.decode::<Self>().map_err(VersionError::Decode),
            found => Err(VersionError::TooOld { found, oldest: 1 }),
        }
    }
}

/// One kind of plant: what a rule places and a renderer draws, its index in [`FoliageDocument::kinds`] being
/// what a scatter set names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct FoliageKind {
    /// Unique among the document's kinds: its identity.
    pub name: String,
    pub model: FoliageModel,
    /// Its trunk's collider, a tree's alone (see the [module docs](self#trunks)): none by default, so it collides
    /// with nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trunk: Option<Trunk>,
    /// Whether it's drawn as an impostor past its last level (M6 W16): a tree's alone, opted in, since a zone
    /// holds at most [`MAX_IMPOSTOR_KINDS`]. The cook bakes it an atlas; a tree without one draws its coarsest
    /// level out to the field's radius.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub impostor: bool,
    /// What falls from its canopy, a tree's alone (see the [module docs](self#shedding)): nothing by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[reflect(default)]
    pub shed: Option<Shed>,
    /// The palette its plants take, by name, of its model's foliage materials (see the
    /// [module docs](self#palettes)): none takes each material's first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[reflect(default)]
    pub palette: Option<String>,
}

/// What falls from a tree kind's canopy (M6 G5, see the [module docs](self#shedding)): the same plain value in the
/// document and the cooked kinds.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
#[rkyv(derive(Debug))]
pub struct Shed {
    /// The effect of the world's library each leaf plays, by name: one whose particle is one leaf
    /// (`falling_leaf`, `petal`).
    pub effect: String,
    /// Leaves a second from each chunk of its plants near the camera, in an even wind: the wind's gusts swell and
    /// slacken it. Above 0, at most [`MAX_SHED_PER_SECOND`].
    pub per_second: f32,
    /// Leaves a blow landing in its canopy shakes loose at once, at most [`MAX_SHED_BURST`]: 0 for none.
    #[serde(default)]
    pub burst: u32,
    /// The colour its leaves fall in, each 0 to 1, its canopy's own: the world varies each leaf's a little toward
    /// autumn's. None falls in the world's leaf colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 3]>,
}

impl Shed {
    /// What's wrong with it, by field.
    fn check(&self) -> Result<(), (String, String)> {
        check_name(&self.effect).map_err(|problem| ("effect".to_owned(), problem))?;
        if !(self.per_second.is_finite() && self.per_second > 0.0 && self.per_second <= MAX_SHED_PER_SECOND) {
            let problem = format!("{} isn't above 0 and at most {MAX_SHED_PER_SECOND}", self.per_second);
            return Err(("per_second".to_owned(), problem));
        }
        if self.burst > MAX_SHED_BURST {
            return Err(("burst".to_owned(), format!("{} is more than {MAX_SHED_BURST}", self.burst)));
        }
        if let Some(color) = self.color
            && !color.iter().all(|channel| (0.0..=1.0).contains(channel))
        {
            return Err(("color".to_owned(), format!("{color:?} isn't 0 to 1 in each channel")));
        }
        Ok(())
    }
}

impl ArchivedShed {
    #[must_use]
    pub fn to_native(&self) -> Shed {
        Shed {
            effect: self.effect.as_str().to_owned(),
            per_second: self.per_second.to_native(),
            burst: self.burst.to_native(),
            color: self.color.as_ref().map(|color| color.map(|channel| channel.to_native())),
        }
    }
}

/// A tree's trunk as the simulation meets it: an upright capsule of `radius`, reaching `height` metres over its
/// root, both at scale 1 (see the [module docs](self#trunks)): the tree's own numbers, written by whoever grew it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Trunk {
    /// From [`MIN_TRUNK_RADIUS`] to [`MAX_TRUNK_RADIUS`].
    pub radius: f32,
    /// From twice the radius to [`MAX_TRUNK_HEIGHT`].
    pub height: f32,
}

/// A trunk's capsule, placed: what a collider set holds of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrunkCapsule {
    /// Its middle, in metres in the zone's space.
    pub centre: [f32; 3],
    /// Its cylinder's half height, along +Y.
    pub half_height: f32,
    pub radius: f32,
}

impl Trunk {
    /// The capsule of the trunk of the plant `instance`: from its radius under the root to its height over it,
    /// scaled by the instance's scale (see the [module docs](self#trunks)).
    #[must_use]
    pub fn capsule(self, instance: ScatterInstance) -> TrunkCapsule {
        let scale = instance.scale();
        let (radius, height) = (self.radius * scale, self.height * scale);
        // A cylinder from the root to `height − radius`, and a cap at each end.
        let half_height = (height - radius) * 0.5;
        let [x, y, z] = instance.position;
        TrunkCapsule { centre: [x, y + half_height, z], half_height, radius }
    }

    fn check(self) -> Result<(), (String, String)> {
        check_positive_in(self.radius, MIN_TRUNK_RADIUS, MAX_TRUNK_RADIUS)
            .map_err(|problem| ("radius".to_owned(), problem))?;
        check_positive_in(self.height, 2.0 * self.radius, MAX_TRUNK_HEIGHT)
            .map_err(|problem| ("height".to_owned(), problem))
    }
}

/// The name of the collider a plant's trunk joins its zone's colliders as: `foliage` and its stable ID in hex,
/// which sorts by the ID.
#[must_use]
pub fn trunk_name(id: u64) -> String {
    format!("foliage {id:016x}")
}

/// What a kind draws, by a mesh's sidecar ID. The same plain value in the document and the cooked kinds.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[rkyv(derive(Debug))]
pub enum FoliageModel {
    /// A species the tree generator grows, at one age (`sapphire_pipeline::tree`): what G1b gives a trunk and
    /// W16 an impostor.
    Tree(AssetId),
    /// Ground cover: a bush, a fern, flowers, a grass clump, rocks.
    Cover(AssetId),
}

impl FoliageModel {
    /// Its mesh.
    #[must_use]
    pub fn mesh(self) -> AssetId {
        match self {
            Self::Tree(mesh) | Self::Cover(mesh) => mesh,
        }
    }
}

impl ArchivedFoliageModel {
    #[must_use]
    pub fn to_native(&self) -> FoliageModel {
        match self {
            Self::Tree(mesh) => FoliageModel::Tree(*mesh),
            Self::Cover(mesh) => FoliageModel::Cover(*mesh),
        }
    }
}

/// Ground a rule may place on: outlines in X and Z, each closed back to its first point, a point inside an odd
/// number of them inside the layer (so one outline inside another is a hole). Terrain's material layers (W12a)
/// will be layers too.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct FoliageLayer {
    /// Unique among the document's layers: what rules name it by.
    pub name: String,
    pub outlines: Vec<Vec<[f32; 2]>>,
}

/// Sparse plants by rule: trees, bushes, rocks, flowers (see [`place`]). A rule written without its optional
/// fields, as the editor's foliage pane adds one (M6 G7), reflects with their defaults too.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct FoliageRule {
    /// Unique among the document's rules and grass: what its plants' IDs hash, so renaming it is a new rule.
    pub name: String,
    /// One of the document's kinds, by name.
    pub kind: String,
    /// The layers it places on, by name: at least one.
    pub on: Vec<String>,
    /// Plants a hundred square metres, on average, before clustering: at most `100 / (4 · spacing²)`.
    pub per_100m2: f32,
    /// The closest two of its plants stand, in metres, from [`MIN_SPACING`].
    pub spacing: f32,
    /// The ground's slope it grows on, from and to, in degrees from level: 0 to 90 by default.
    #[serde(default = "any_slope", skip_serializing_if = "is_any_slope")]
    #[reflect(default = "any_slope")]
    pub slope_degrees: [f32; 2],
    /// The ground's height it grows between, in metres: anywhere when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[reflect(default)]
    pub height: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[reflect(default)]
    pub cluster: Option<Cluster>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[reflect(default)]
    pub avoid: Vec<Avoid>,
    /// Its plants' scales, from and to, within [`MIN_SCALE`] and [`MAX_SCALE`]: 1 by default.
    #[serde(default = "unit_scale", skip_serializing_if = "is_unit_scale")]
    #[reflect(default = "unit_scale")]
    pub scale: [f32; 2],
    /// Moves where its plants stand, never their IDs.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[reflect(default)]
    pub seed: u32,
}

/// Grass: dense clumps by the square metre, with no spacing, placed after every rule (see [`place`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct GrassRule {
    /// Unique among the document's rules and grass.
    pub name: String,
    /// One of the document's kinds, by name.
    pub kind: String,
    /// The layers it grows on, by name: at least one.
    pub on: Vec<String>,
    /// Clumps a square metre, before clustering, up to [`MAX_GRASS_PER_M2`].
    pub per_m2: f32,
    #[serde(default = "any_slope", skip_serializing_if = "is_any_slope")]
    pub slope_degrees: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cluster: Option<Cluster>,
    /// What it keeps away from: kinds the rules placed, and areas.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<Avoid>,
    #[serde(default = "unit_scale", skip_serializing_if = "is_unit_scale")]
    pub scale: [f32; 2],
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seed: u32,
}

/// Patches: a value noise of `scale` metres that thins and thickens a rule's plants, by `contrast` from 0 (even
/// everywhere) to 1 (bare between patches), its average density the rule's.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Cluster {
    pub scale: f32,
    pub contrast: f32,
}

/// What a rule's plants keep away from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub enum Avoid {
    /// Plants of these kinds an earlier rule placed, by more than `distance` metres across the ground: the
    /// ferns that keep off an oak's trunk. Grass may name any kind a rule places.
    Kinds { kinds: Vec<String>, distance: f32 },
    /// A clearing: no root inside the shape about `position`.
    Area { position: [f32; 3], shape: ZoneShape },
    /// The zone's splines it names, or every one if it names none, by more than `distance` metres across the
    /// ground, whatever their height: a path's verge. A camera's rail over a wood would clear what's under it
    /// too, so name the splines meant.
    Splines {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        names: Vec<String>,
        distance: f32,
    },
    /// The footprints of the zone's placements and its mesh `instances`, its backdrop's aside, by more than
    /// `distance` metres: nothing grows through a house or a rock. An instance's footprint is its cooked
    /// mesh's whole bounds, turned, tipped and scaled as it is and laid flat, so a tree's keeps plants off
    /// the square under its crown, not its trunk alone. A mesh a terrain tile names as its stand-in isn't
    /// kept off: it is the ground the plants stand on.
    Placements { distance: f32 },
    /// The zone's water bodies, by more than `distance` metres from their edges, and never in one.
    Water { distance: f32 },
}

fn any_slope() -> [f32; 2] {
    [0.0, 90.0]
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_any_slope(value: &[f32; 2]) -> bool {
    *value == any_slope()
}

fn unit_scale() -> [f32; 2] {
    [1.0, 1.0]
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_unit_scale(value: &[f32; 2]) -> bool {
    *value == unit_scale()
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// What every rule and every grass rule share, as the checks and the placement read them.
pub(crate) struct RuleView<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub on: &'a [String],
    pub slope_degrees: [f32; 2],
    pub height: Option<[f32; 2]>,
    pub cluster: Option<Cluster>,
    pub avoid: &'a [Avoid],
    pub scale: [f32; 2],
    pub seed: u32,
}

impl FoliageRule {
    pub(crate) fn view(&self) -> RuleView<'_> {
        RuleView {
            name: &self.name,
            kind: &self.kind,
            on: &self.on,
            slope_degrees: self.slope_degrees,
            height: self.height,
            cluster: self.cluster,
            avoid: &self.avoid,
            scale: self.scale,
            seed: self.seed,
        }
    }
}

impl GrassRule {
    pub(crate) fn view(&self) -> RuleView<'_> {
        RuleView {
            name: &self.name,
            kind: &self.kind,
            on: &self.on,
            slope_degrees: self.slope_degrees,
            height: self.height,
            cluster: self.cluster,
            avoid: &self.avoid,
            scale: self.scale,
            seed: self.seed,
        }
    }
}

impl FoliageDocument {
    /// Reads a document from RON text and checks it.
    pub fn from_ron(text: &str) -> Result<Self, ZoneError> {
        let document: Self = sapphire_serialize::from_ron(text).map_err(Box::new)?;
        document.check()?;
        Ok(document)
    }

    /// The index of the kind named `name`.
    #[must_use]
    pub fn kind_index(&self, name: &str) -> Option<usize> {
        self.kinds.iter().position(|kind| kind.name == name)
    }

    /// The document a cooked foliage's `grass` text holds ([`ArchivedFoliage::grass_document`]), read and
    /// checked: `None` for no text, the foliage of a zone with no grass. A text of its own, so a stage can read
    /// it off the frame's thread (M6 W15a).
    ///
    /// # Errors
    ///
    /// When `text` doesn't read as a foliage document, or the document fails its check.
    pub fn of_grass(text: &str) -> Result<Option<Self>, ZoneError> {
        if text.is_empty() {
            return Ok(None);
        }
        let document: Self = sapphire_serialize::from_ron(text)
            .map_err(|error| ZoneError::invalid("grass", error.to_string()))?;
        document.check()?;
        Ok(Some(document))
    }

    /// Checks everything that needs nothing outside the document, naming the field. Whether each kind's mesh
    /// is a mesh is the cook's to say.
    pub fn check(&self) -> Result<(), ZoneError> {
        for (list, count, most) in [
            ("kinds", self.kinds.len(), MAX_KINDS),
            ("layers", self.layers.len(), MAX_RULES),
            ("rules", self.rules.len(), MAX_RULES),
            ("grass", self.grass.len(), MAX_RULES),
        ] {
            if count > most {
                return Err(ZoneError::invalid(list, format!("{count} is more than the {most} it may hold")));
            }
        }
        check_names("kinds", self.kinds.iter().map(|kind| kind.name.as_str()))?;
        // A tile's slots name a kind by its name's hash (M6 G7): two kinds may not share one.
        for (index, kind) in self.kinds.iter().enumerate() {
            let key = edit::kind_key(&kind.name);
            if self.kinds[..index].iter().any(|earlier| edit::kind_key(&earlier.name) == key) {
                let problem =
                    "its name's hash is an earlier kind's: a tile of strokes couldn't tell them apart";
                return Err(ZoneError::invalid(format!("kinds[{index}].name"), problem));
            }
        }
        for (index, kind) in self.kinds.iter().enumerate() {
            let Some(trunk) = kind.trunk else { continue };
            if !matches!(kind.model, FoliageModel::Tree(_)) {
                let problem = "only a tree has a trunk: ground cover collides with nothing";
                return Err(ZoneError::invalid(format!("kinds[{index}].trunk"), problem));
            }
            trunk.check().map_err(|(field, problem)| {
                ZoneError::invalid(format!("kinds[{index}].trunk.{field}"), problem)
            })?;
        }
        check_impostors(self.kinds.iter().map(|kind| (kind.impostor, kind.model)))?;
        for (index, kind) in self.kinds.iter().enumerate() {
            let Some(shed) = &kind.shed else { continue };
            if !matches!(kind.model, FoliageModel::Tree(_)) {
                let problem = "only a tree sheds: ground cover has no canopy";
                return Err(ZoneError::invalid(format!("kinds[{index}].shed"), problem));
            }
            shed.check().map_err(|(field, problem)| {
                ZoneError::invalid(format!("kinds[{index}].shed.{field}"), problem)
            })?;
        }
        check_names("layers", self.layers.iter().map(|layer| layer.name.as_str()))?;
        for (index, layer) in self.layers.iter().enumerate() {
            check_layer(layer).map_err(|(field, problem)| {
                ZoneError::invalid(format!("layers[{index}].outlines{field}"), problem)
            })?;
        }
        self.check_strokes()?;
        self.check_walls()?;
        check_names("rules", self.rules.iter().map(|rule| rule.name.as_str()))?;
        check_names("grass", self.grass.iter().map(|rule| rule.name.as_str()))?;
        // Rules and grass share one space of names, as their plants' IDs do.
        if let Some(index) =
            self.grass.iter().position(|grass| self.rules.iter().any(|rule| rule.name == grass.name))
        {
            let problem =
                format!("`{}` is a rule's name too, and names are identities", self.grass[index].name);
            return Err(ZoneError::invalid(format!("grass[{index}].name"), problem));
        }
        for (index, rule) in self.rules.iter().enumerate() {
            let field = |name: &str| format!("rules[{index}].{name}");
            let earlier: BTreeSet<&str> = self.rules[..index].iter().map(|rule| rule.kind.as_str()).collect();
            self.check_rule(&rule.view(), &earlier)
                .map_err(|(name, problem)| ZoneError::invalid(field(&name), problem))?;
            check_positive_in(rule.spacing, MIN_SPACING, MAX_COORDINATE)
                .map_err(|problem| ZoneError::invalid(field("spacing"), problem))?;
            let most = place::most_per_100m2(rule.spacing);
            if !(rule.per_100m2.is_finite() && rule.per_100m2 > 0.0 && rule.per_100m2 <= most) {
                let problem = format!(
                    "{} isn't above 0 and at most the {most} a spacing of {} m allows",
                    rule.per_100m2, rule.spacing
                );
                return Err(ZoneError::invalid(field("per_100m2"), problem));
            }
        }
        let placed: BTreeSet<&str> = self.rules.iter().map(|rule| rule.kind.as_str()).collect();
        for (index, grass) in self.grass.iter().enumerate() {
            let field = |name: &str| format!("grass[{index}].{name}");
            // Grass is placed about the camera at run time (M6 W15a), and fades by its ring there: a kind the
            // rules place zone-wide would fade with it.
            if placed.contains(grass.kind.as_str()) {
                let problem = format!(
                    "`{}` is a rule's kind too: grass fades at the edge of its ring about the camera, so its \
                     kind can't also be placed zone-wide by a rule",
                    grass.kind
                );
                return Err(ZoneError::invalid(field("kind"), problem));
            }
            // The footprints of the zone's placements are a cook's alone (M6 G1b), and grass is placed at run
            // time, where it couldn't keep off them: refused rather than dropped.
            if let Some(at) = grass.avoid.iter().position(|avoid| matches!(avoid, Avoid::Placements { .. })) {
                let problem = "grass can't keep off placements yet: their footprints are the cook's alone, and \
                               grass is placed at run time";
                return Err(ZoneError::invalid(field(&format!("avoid[{at}]")), problem));
            }
            self.check_rule(&grass.view(), &placed)
                .map_err(|(name, problem)| ZoneError::invalid(field(&name), problem))?;
            check_positive_in(grass.per_m2, f32::MIN_POSITIVE, MAX_GRASS_PER_M2)
                .map_err(|problem| ZoneError::invalid(field("per_m2"), problem))?;
            if self.kind_index(&grass.kind).is_some_and(|kind| self.kinds[kind].trunk.is_some()) {
                let problem = format!("`{}` has a trunk, and grass is never solid", grass.kind);
                return Err(ZoneError::invalid(field("kind"), problem));
            }
        }
        Ok(())
    }

    /// Checks its wall strokes (M6 G10): at most [`MAX_RULES`], each a name of its own among the rules' and the
    /// grass's too (their plants' IDs share one space), hanging a cover kind the document has that no rule or
    /// grass places (the cook marks a hung kind a vine, every plant of it), and its vines as
    /// [`WallStroke::check_vines`] says.
    fn check_walls(&self) -> Result<(), ZoneError> {
        if self.walls.len() > MAX_RULES {
            let problem = format!("{} is more than the {MAX_RULES} it may hold", self.walls.len());
            return Err(ZoneError::invalid("walls", problem));
        }
        check_names("walls", self.walls.iter().map(|wall| wall.name.as_str()))?;
        for (index, wall) in self.walls.iter().enumerate() {
            let field = |name: &str| format!("walls[{index}].{name}");
            let taken =
                self.rules.iter().map(|rule| &rule.name).chain(self.grass.iter().map(|grass| &grass.name));
            if taken.into_iter().any(|name| *name == wall.name) {
                let problem = format!("`{}` is a rule's name too, and names are identities", wall.name);
                return Err(ZoneError::invalid(field("name"), problem));
            }
            let Some(kind) = self.kind_index(&wall.kind) else {
                let problem = format!("`{}` isn't one of the document's kinds", wall.kind);
                return Err(ZoneError::invalid(field("kind"), problem));
            };
            let placed = (self.rules.iter().map(|rule| ("rule", &rule.name, &rule.kind)))
                .chain(self.grass.iter().map(|grass| ("grass", &grass.name, &grass.kind)))
                .find(|(_, _, kind)| **kind == wall.kind);
            let placed = placed.map(|(what, name, _)| format!("{what} `{name}`"));
            check_vine(&wall.kind, self.kinds[kind].model, placed.as_deref())
                .map_err(|problem| ZoneError::invalid(field("kind"), problem))?;
            wall.check_vines().map_err(|(name, problem)| ZoneError::invalid(field(&name), problem))?;
        }
        Ok(())
    }

    /// Its strokes' tiles: at most one a cell, each tile once, each cell within the grid's reach.
    fn check_strokes(&self) -> Result<(), ZoneError> {
        if self.strokes.len() > MAX_CELLS {
            let problem = format!("{} is more than the {MAX_CELLS} tiles it may name", self.strokes.len());
            return Err(ZoneError::invalid("strokes", problem));
        }
        let (mut cells, mut tiles) = (BTreeMap::new(), BTreeMap::new());
        let reach = MAX_COORDINATE as u32;
        for (index, entry) in self.strokes.iter().enumerate() {
            let field = |name: &str| format!("strokes[{index}].{name}");
            if entry.cell.iter().any(|value| value.unsigned_abs() > reach) {
                let problem = format!("{:?} is past the zone's reach", entry.cell);
                return Err(ZoneError::invalid(field("cell"), problem));
            }
            if let Some(first) = cells.insert(entry.cell, index) {
                let problem = format!("{:?} is strokes[{first}]'s cell too: one tile a cell", entry.cell);
                return Err(ZoneError::invalid(field("cell"), problem));
            }
            if let Some(first) = tiles.insert(entry.tile, index) {
                let problem = format!("{} is strokes[{first}]'s tile too", entry.tile);
                return Err(ZoneError::invalid(field("tile"), problem));
            }
        }
        Ok(())
    }

    /// The tile of strokes it names for `cell`, by its sidecar ID.
    #[must_use]
    pub fn stroke_tile(&self, cell: CellCoord) -> Option<AssetId> {
        self.strokes.iter().find(|entry| entry.cell == [cell.x, cell.z]).map(|entry| entry.tile)
    }

    /// What's wrong with what a rule and grass share, with its field: `earlier` is the kinds it may avoid.
    fn check_rule(&self, rule: &RuleView<'_>, earlier: &BTreeSet<&str>) -> Result<(), (String, String)> {
        let at = |name: &'static str| move |problem: String| (name.to_owned(), problem);
        if self.kind_index(rule.kind).is_none() {
            return Err(("kind".to_owned(), format!("`{}` isn't one of the document's kinds", rule.kind)));
        }
        if rule.on.is_empty() {
            return Err(("on".to_owned(), "it names no layer, so it places nothing".to_owned()));
        }
        for (index, layer) in rule.on.iter().enumerate() {
            if !self.layers.iter().any(|known| known.name == *layer) {
                return Err((
                    format!("on[{index}]"),
                    format!("`{layer}` isn't one of the document's layers"),
                ));
            }
        }
        let [low, high] = rule.slope_degrees;
        if !(low.is_finite() && high.is_finite() && 0.0 <= low && low <= high && high <= 90.0) {
            return Err((
                "slope_degrees".to_owned(),
                format!("({low}, {high}) doesn't rise from 0 to at most 90"),
            ));
        }
        if let Some([low, high]) = rule.height {
            check_finite(low).and_then(|()| check_finite(high)).map_err(at("height"))?;
            if !(low <= high && low.abs() <= MAX_COORDINATE && high.abs() <= MAX_COORDINATE) {
                return Err((
                    "height".to_owned(),
                    format!("({low}, {high}) doesn't rise within {MAX_COORDINATE} m"),
                ));
            }
        }
        if let Some(cluster) = rule.cluster {
            check_positive_in(cluster.scale, 1.0, MAX_COORDINATE).map_err(at("cluster.scale"))?;
            if !(cluster.contrast.is_finite() && (0.0..=1.0).contains(&cluster.contrast)) {
                return Err((
                    "cluster.contrast".to_owned(),
                    format!("{} isn't from 0 to 1", cluster.contrast),
                ));
            }
        }
        for (index, avoid) in rule.avoid.iter().enumerate() {
            let field = |name: &str| format!("avoid[{index}].{name}");
            match avoid {
                Avoid::Kinds { kinds, distance } => {
                    if kinds.is_empty() {
                        return Err((field("kinds"), "it names no kind".to_owned()));
                    }
                    for (which, kind) in kinds.iter().enumerate() {
                        if !earlier.contains(kind.as_str()) {
                            let problem = format!("`{kind}` is placed by no rule before this one");
                            return Err((field(&format!("kinds[{which}]")), problem));
                        }
                    }
                    check_positive_in(*distance, f32::MIN_POSITIVE, MAX_AVOID_DISTANCE)
                        .map_err(|problem| (field("distance"), problem))?;
                }
                Avoid::Area { position, shape } => {
                    check_position(*position).map_err(|problem| (field("position"), problem))?;
                    shape.check().map_err(|problem| (field("shape"), problem))?;
                }
                Avoid::Splines { names, distance } => {
                    for (which, name) in names.iter().enumerate() {
                        check_name(name).map_err(|problem| (field(&format!("names[{which}]")), problem))?;
                    }
                    check_positive_in(*distance, f32::MIN_POSITIVE, MAX_AVOID_DISTANCE)
                        .map_err(|problem| (field("distance"), problem))?;
                }
                Avoid::Placements { distance } | Avoid::Water { distance } => {
                    check_positive_in(*distance, f32::MIN_POSITIVE, MAX_AVOID_DISTANCE)
                        .map_err(|problem| (field("distance"), problem))?;
                }
            }
        }
        let [low, high] = rule.scale;
        if !(low.is_finite() && high.is_finite() && MIN_SCALE <= low && low <= high && high <= MAX_SCALE) {
            let problem = format!("({low}, {high}) doesn't rise within {MIN_SCALE} to {MAX_SCALE}");
            return Err(("scale".to_owned(), problem));
        }
        Ok(())
    }

    /// The cells a zone on `grid` gives a scatter set: each whose square meets the bounds of a layer a rule or
    /// grass places on, and each a wall stroke's vine hangs in (M6 G10), by ascending `[x, z]`. Some may hold no plant. The document must be [checked](Self::check).
    pub fn cells(&self, grid: Grid) -> Result<Vec<CellCoord>, ZoneError> {
        let used: BTreeSet<&str> = (self.rules.iter().flat_map(|rule| &rule.on))
            .chain(self.grass.iter().flat_map(|grass| &grass.on))
            .map(String::as_str)
            .collect();
        let mut cells = BTreeSet::new();
        for layer in self.layers.iter().filter(|layer| used.contains(layer.name.as_str())) {
            for outline in &layer.outlines {
                let [mut min, mut max] = [outline[0], outline[0]];
                for point in outline {
                    min = [min[0].min(point[0]), min[1].min(point[1])];
                    max = [max[0].max(point[0]), max[1].max(point[1])];
                }
                let low = grid.cell_of([min[0], 0.0, min[1]]);
                let high = grid.cell_of([max[0], 0.0, max[1]]);
                let span = (i64::from(high.x - low.x) + 1) * (i64::from(high.z - low.z) + 1);
                if span > MAX_CELLS as i64 {
                    let problem = format!("its outlines reach more than the {MAX_CELLS} cells foliage may");
                    return Err(ZoneError::invalid(format!("layers `{}`", layer.name), problem));
                }
                for x in low.x..=high.x {
                    for z in low.z..=high.z {
                        cells.insert(CellCoord { x, z });
                    }
                }
                if cells.len() > MAX_CELLS {
                    let problem = format!("its layers reach more than the {MAX_CELLS} cells foliage may");
                    return Err(ZoneError::invalid("layers", problem));
                }
            }
        }
        // Each wall stroke's vine's (M6 G10), wherever it hangs.
        cells.extend(
            self.walls.iter().flat_map(|wall| wall.vines.iter()).map(|vine| grid.cell_of(vine.position)),
        );
        if cells.len() > MAX_CELLS {
            let problem = format!("its layers and walls reach more than the {MAX_CELLS} cells foliage may");
            return Err(ZoneError::invalid("walls", problem));
        }
        Ok(cells.into_iter().collect())
    }

    /// Whether a rule places a kind with a trunk, so that a zone of it joins trunks to its colliders: what a cook
    /// plans by, before anything is placed. Grass can't place one.
    #[must_use]
    pub fn has_trunks(&self) -> bool {
        let trunked = |name: &str| self.kind_index(name).is_some_and(|kind| self.kinds[kind].trunk.is_some());
        self.rules.iter().any(|rule| trunked(&rule.kind))
    }

    /// Whether a rule or grass keeps off what `picks` picks out of its `avoid`: what of the zone a cook must
    /// hand placement ([`Surroundings`]).
    #[must_use]
    pub fn avoids(&self, picks: impl Fn(&Avoid) -> bool) -> bool {
        (self.rules.iter().flat_map(|rule| &rule.avoid))
            .chain(self.grass.iter().flat_map(|grass| &grass.avoid))
            .any(picks)
    }

    /// Every spline a rule or grass names to keep off, each once, by name: what a cook holds to the zone's.
    #[must_use]
    pub fn avoided_splines(&self) -> BTreeSet<&str> {
        let avoids = (self.rules.iter().flat_map(|rule| &rule.avoid))
            .chain(self.grass.iter().flat_map(|grass| &grass.avoid));
        let named = avoids.filter_map(|avoid| match avoid {
            Avoid::Splines { names, .. } => Some(names.iter().map(String::as_str)),
            _ => None,
        });
        named.flatten().collect()
    }

    /// Its kinds, cooked as the document whose sidecar's ID is `id`: what a renderer loads beside a zone's
    /// scatter sets, and the document itself where it has grass, which the run time places (M6 W15a). Each kind
    /// with `impostor` names its impostor atlas ([`ImpostorAtlas::of`]), which the cook bakes beside the
    /// document (M6 W16). A kind a wall stroke hangs is a vine (M6 G10). A kind naming a palette cooks to its
    /// place in each material that holds it (M6 G4b), resolved against `palettes` of its model: each of the
    /// model's material slots' palette names, in slot order, none for a material of another family (see the
    /// [module docs](self#palettes)); it's asked only of a kind naming one.
    ///
    /// # Errors
    ///
    /// A kind's palette that none of its model's foliage materials holds, or that one past its model's first
    /// [`PALETTE_SLOTS`] materials holds.
    pub fn cook(
        &self,
        id: AssetId,
        palettes: impl Fn(FoliageModel) -> Vec<Vec<String>>,
    ) -> Result<Foliage, ZoneError> {
        let mut kinds = Vec::with_capacity(self.kinds.len());
        for (index, kind) in self.kinds.iter().enumerate() {
            let palettes = match &kind.palette {
                Some(name) => palette_places(name, &palettes(kind.model))
                    .map_err(|problem| ZoneError::invalid(format!("kinds[{index}].palette"), problem))?,
                None => 0,
            };
            kinds.push(CookedFoliageKind {
                id: Name::new(&kind.name).as_u64(),
                name: kind.name.clone(),
                model: kind.model,
                grass: self.grass.iter().any(|grass| grass.kind == kind.name),
                vine: self.walls.iter().any(|wall| wall.kind == kind.name),
                impostor: kind.impostor.then(|| ImpostorAtlas::of(id, &kind.name)),
                shed: kind.shed.clone(),
                palettes,
            });
        }
        let grass = if self.grass.is_empty() {
            String::new()
        } else {
            sapphire_serialize::to_ron(self).expect("a foliage document writes")
        };
        Ok(Foliage { kinds, grass })
    }

    /// The names of the kinds that ask for an impostor atlas, in order (M6 W16): trees alone, at most
    /// [`MAX_IMPOSTOR_KINDS`] once checked.
    pub fn impostor_kinds(&self) -> impl Iterator<Item = &str> {
        self.kinds.iter().filter(|kind| kind.impostor).map(|kind| kind.name.as_str())
    }
}

fn check_vine(name: &str, model: FoliageModel, placed_by: Option<&str>) -> Result<(), String> {
    if matches!(model, FoliageModel::Tree(_)) {
        return Err(format!("`{name}` is a tree: a wall hangs ground cover, a vine"));
    }
    if let Some(placed) = placed_by {
        return Err(format!("`{name}` is placed by {placed}: a wall's kind is its own"));
    }
    Ok(())
}

/// Refuses an impostor on a kind that isn't a tree, and more than [`MAX_IMPOSTOR_KINDS`] (spec §3.4).
fn check_impostors(kinds: impl Iterator<Item = (bool, FoliageModel)>) -> Result<(), ZoneError> {
    let mut count = 0;
    for (index, (impostor, model)) in kinds.enumerate() {
        if !impostor {
            continue;
        }
        if !matches!(model, FoliageModel::Tree(_)) {
            let problem = "only a tree is drawn as an impostor: ground cover never reaches the far field";
            return Err(ZoneError::invalid(format!("kinds[{index}].impostor"), problem));
        }
        count += 1;
    }
    if count > MAX_IMPOSTOR_KINDS {
        let problem = format!(
            "{count} kinds ask for an impostor, more than the {MAX_IMPOSTOR_KINDS} a zone holds (spec §3.4): \
                 keep it to the kinds seen most at a distance, and the rest draw their coarsest level"
        );
        return Err(ZoneError::invalid("kinds", problem));
    }
    Ok(())
}

/// Where `name` stands among each of a model's material slots' palettes (`materials`, each slot's palettes' names,
/// none for a material of another family), two bits a slot ([`CookedFoliageKind::palettes`]): 0 where a slot's
/// material doesn't hold it, so that it draws its first. At least one must hold it, within the first
/// [`PALETTE_SLOTS`].
fn palette_places(name: &str, materials: &[Vec<String>]) -> Result<u32, String> {
    let mut places = 0u32;
    let mut held = false;
    for (slot, palettes) in materials.iter().enumerate() {
        let Some(place) = palettes.iter().position(|palette| palette == name) else { continue };
        if slot >= PALETTE_SLOTS {
            return Err(format!(
                "`{name}` is held by material slot {slot}, past the {PALETTE_SLOTS} a kind resolves"
            ));
        }
        if place >= MAX_PALETTES {
            return Err(format!("`{name}` is palette {place}, past the {MAX_PALETTES} a material holds"));
        }
        places |= (place as u32) << (2 * slot);
        held = true;
    }
    if !held {
        let all: BTreeSet<&str> = materials.iter().flatten().map(String::as_str).collect();
        return Err(format!("`{name}` isn't a palette of its model's foliage materials, which hold {all:?}"));
    }
    Ok(places)
}

/// Whether a value is finite and within `low..=high`, or what's wrong with it.
fn check_positive_in(value: f32, low: f32, high: f32) -> Result<(), String> {
    if value.is_finite() && low <= value && value <= high {
        Ok(())
    } else {
        Err(format!("{value} isn't from {low} to {high}"))
    }
}

/// What's wrong with a layer's outlines: where (`[2][5]`) and what.
fn check_layer(layer: &FoliageLayer) -> Result<(), (String, String)> {
    if layer.outlines.is_empty() {
        return Err((String::new(), "it has no outline".to_owned()));
    }
    if layer.outlines.len() > MAX_OUTLINES {
        let problem = format!("{} is more than the {MAX_OUTLINES} a layer may hold", layer.outlines.len());
        return Err((String::new(), problem));
    }
    for (index, outline) in layer.outlines.iter().enumerate() {
        if !(3..=MAX_OUTLINE_POINTS).contains(&outline.len()) {
            let problem = format!("{} points isn't from 3 to {MAX_OUTLINE_POINTS}", outline.len());
            return Err((format!("[{index}]"), problem));
        }
        for (point, &[x, z]) in outline.iter().enumerate() {
            check_position([x, 0.0, z]).map_err(|problem| (format!("[{index}][{point}]"), problem))?;
        }
    }
    Ok(())
}

/// A foliage document's kinds, cooked (`.sfoliage`): what each kind of a zone's scatter sets draws. An rkyv
/// archive read in place.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::zone"]
pub struct Foliage {
    /// In the document's order: a scatter set's kind is an index here.
    pub kinds: Vec<CookedFoliageKind>,
    /// The foliage document, as its text, where it has grass rules: what the run time places a zone's grass
    /// from, about the camera ([`ring`], M6 W15a). Empty where it has none.
    pub grass: String,
}

impl Versioned for Foliage {
    /// 1: M6 G1a. 2: a kind's `grass` (M6 G2b). 3: the document for its grass (M6 W15a). 4: a tree kind's
    /// `impostor` (M6 W16). 5: a kind's `shed` (M6 G5). 6: unused: a draft's number, never shipped. 7: a kind's
    /// `vine` (M6 G10). 8: a kind's `palette` (M6 G4b).
    const VERSION: u32 = 8;
}

/// A kind, cooked: see [`FoliageKind`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedFoliageKind {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    pub model: FoliageModel,
    /// A grass rule places it (M6 G2b): it casts no shadow, and the field places its chunks a few a frame.
    pub grass: bool,
    /// A wall stroke hangs it (M6 G10): the field counts its plants as vines, and a tier may draw them only
    /// near (`FieldSettings::vine_reach`).
    pub vine: bool,
    /// A tree's impostor atlas (M6 W16), which the field draws in its coarsest level's place: every tree
    /// kind has one, cover none.
    pub impostor: Option<ImpostorAtlas>,
    /// What falls from its canopy (M6 G5): a tree's, if it sheds.
    pub shed: Option<Shed>,
    /// The palette its plants take (M6 G4b) in each of its model's first [`PALETTE_SLOTS`] material slots, two
    /// bits a slot from the lowest: the place the kind's palette stands among that material's palettes, or 0, its
    /// first, where it doesn't hold it, as in every slot where the document names none ([`Self::palette_of`]).
    pub palettes: u32,
}

impl CookedFoliageKind {
    /// The palette material slot `slot` draws ([`Self::palettes`]): its first past [`PALETTE_SLOTS`].
    #[must_use]
    pub fn palette_of(&self, slot: usize) -> u8 {
        palette_of(self.palettes, slot)
    }
}

/// The palette material slot `slot` draws by a kind's [`CookedFoliageKind::palettes`] (M6 G4b): its two bits, or
/// 0, its first, past [`PALETTE_SLOTS`].
#[must_use]
pub fn palette_of(palettes: u32, slot: usize) -> u8 {
    if slot < PALETTE_SLOTS { ((palettes >> (2 * slot)) & 3) as u8 } else { 0 }
}

/// A tree kind's impostor atlas (M6 W16): two textures of 12 × 12 views of its LOD0, baked by the cook
/// beside its foliage document (`sapphire_pipeline::bake::foliage::impostor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct ImpostorAtlas {
    /// Its albedo with coverage (sRGB colour).
    pub albedo: AssetId,
    /// Its surface: the volume normal packed octahedrally, the occlusion and the depth (linear).
    pub surface: AssetId,
}

impl ImpostorAtlas {
    /// The atlas of kind `kind` of the foliage document whose sidecar's ID is `document`: its sub-assets
    /// [`impostor_part`]`(kind, "albedo")` and `(kind, "surface")`.
    #[must_use]
    pub fn of(document: AssetId, kind: &str) -> Self {
        Self {
            albedo: document.sub_asset(&impostor_part(kind, "albedo")),
            surface: document.sub_asset(&impostor_part(kind, "surface")),
        }
    }
}

impl ArchivedImpostorAtlas {
    #[must_use]
    pub fn to_native(&self) -> ImpostorAtlas {
        ImpostorAtlas { albedo: self.albedo, surface: self.surface }
    }
}

/// The part one map of a kind's impostor atlas is among its foliage document's sub-assets:
/// `impostor/<kind>/<map>`. Never changed: its ID is derived from it.
#[must_use]
pub fn impostor_part(kind: &str, map: &str) -> String {
    format!("impostor/{kind}/{map}")
}

impl Foliage {
    pub fn to_cooked(&self) -> Result<AlignedVec, ZoneError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and every value a reader leans on.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedFoliage, ZoneError> {
        let foliage = sapphire_serialize::access::<Self>(bytes)?;
        foliage.validate()?;
        Ok(foliage)
    }
}

impl ArchivedFoliage {
    /// The document its grass is placed from, read and checked: `None` where it has no grass.
    ///
    /// # Errors
    ///
    /// When its text doesn't read as a foliage document, or the document fails its check.
    pub fn grass_document(&self) -> Result<Option<FoliageDocument>, ZoneError> {
        FoliageDocument::of_grass(self.grass.as_str())
    }

    /// Every mesh its kinds draw, in their order: what ships in its zone's pack.
    #[must_use]
    pub fn meshes(&self) -> Vec<AssetId> {
        self.kinds.iter().map(|kind| kind.model.to_native().mesh()).collect()
    }

    /// Every impostor atlas's textures (M6 W16), albedo then surface, kind by kind: what ships beside them.
    #[must_use]
    pub fn impostor_textures(&self) -> Vec<AssetId> {
        let atlases =
            self.kinds.iter().filter_map(|kind| kind.impostor.as_ref().map(|atlas| atlas.to_native()));
        atlases.flat_map(|atlas| [atlas.albedo, atlas.surface]).collect()
    }

    /// Checks everything a reader leans on, whatever wrote these bytes: at most [`MAX_KINDS`], each named, its
    /// ID its name's hash, no two alike.
    pub fn validate(&self) -> Result<(), ZoneError> {
        if self.kinds.len() > MAX_KINDS {
            let problem =
                format!("{} kinds is more than the {MAX_KINDS} a document may hold", self.kinds.len());
            return Err(ZoneError::invalid("kinds", problem));
        }
        check_impostors(self.kinds.iter().map(|kind| (kind.impostor.is_some(), kind.model.to_native())))?;
        let mut seen = BTreeSet::new();
        for kind in self.kinds.iter() {
            let invalid =
                |problem: String| ZoneError::invalid(format!("kinds `{}`", kind.name.as_str()), problem);
            check_name(kind.name.as_str()).map_err(invalid)?;
            if kind.id.to_native() != Name::new(kind.name.as_str()).as_u64() {
                return Err(invalid("its ID isn't its name's hash".to_owned()));
            }
            if !seen.insert(kind.id.to_native()) {
                return Err(invalid("another kind has its ID".to_owned()));
            }
            if kind.vine {
                check_vine(kind.name.as_str(), kind.model.to_native(), kind.grass.then_some("grass"))
                    .map_err(invalid)?;
            }
            if let Some(shed) = kind.shed.as_ref() {
                if !matches!(kind.model.to_native(), FoliageModel::Tree(_)) {
                    return Err(invalid("it sheds, and only a tree does".to_owned()));
                }
                shed.to_native()
                    .check()
                    .map_err(|(field, problem)| invalid(format!("its shed's {field}: {problem}")))?;
            }
        }
        Ok(())
    }
}

/// One plant as the GPU reads it: 16 bytes (see the [module docs](self#the-instance)).
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    bytemuck::Pod,
    bytemuck::Zeroable,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[repr(C)]
pub struct ScatterInstance {
    /// Its root, in metres in the zone's space.
    pub position: [f32; 3],
    /// Yaw in bits 0 to 7, scale in 8 to 15, tint in 16 to 23, sink in 24 to 31.
    pub packed: u32,
}

const _: () = assert!(size_of::<ArchivedScatterInstance>() == 16);
const _: () = assert!(size_of::<ScatterInstance>() == 16);

impl ScatterInstance {
    /// An instance at `position`, packed from its four bytes.
    #[must_use]
    pub fn new(position: [f32; 3], yaw: u8, scale: u8, tint: u8, sink: u8) -> Self {
        let packed = u32::from_le_bytes([yaw, scale, tint, sink]);
        Self { position, packed }
    }

    /// Its yaw's byte: `yaw · 2π / 256` radians about +Y, counter-clockwise seen from above.
    #[must_use]
    pub fn yaw_byte(self) -> u8 {
        self.packed.to_le_bytes()[0]
    }

    /// Its scale's byte: `0.5 · 4^(byte / 255)`.
    #[must_use]
    pub fn scale_byte(self) -> u8 {
        self.packed.to_le_bytes()[1]
    }

    /// Its tint's byte, for a palette to choose by (G4).
    #[must_use]
    pub fn tint(self) -> u8 {
        self.packed.to_le_bytes()[2]
    }

    /// How far its impostor's card sinks into the drawn ground, by the grid its distance draws at (M6 W16d,
    /// [`sink::sink_metres`]): written by the cook for a tree of a kind with an impostor that stands on the
    /// terrain, 0 for every other plant.
    #[must_use]
    pub fn sink(self) -> u8 {
        self.packed.to_le_bytes()[3]
    }

    /// This instance with its sink byte `sink`.
    #[must_use]
    pub fn with_sink(self, sink: u8) -> Self {
        Self { packed: self.packed & 0x00ff_ffff | u32::from(sink) << 24, ..self }
    }

    /// Its yaw, in radians.
    #[must_use]
    pub fn yaw(self) -> f32 {
        f32::from(self.yaw_byte()) * (std::f32::consts::TAU / 256.0)
    }

    /// Its scale, from [`MIN_SCALE`] to [`MAX_SCALE`].
    #[must_use]
    pub fn scale(self) -> f32 {
        MIN_SCALE * sapphire_math::det::exp2(2.0 * f32::from(self.scale_byte()) / 255.0)
    }
}

/// A cell's plants, cooked (`.sscatter`): its instances by kind, then by chunk, then by ID, each kind's chunks a
/// run of [`Self::chunks`] and each chunk a run of [`Self::instances`]. An rkyv archive read in place.
#[derive(Clone, Debug, Default, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::zone"]
pub struct ScatterSet {
    /// The cell's `[x, z]`.
    pub coord: [i32; 2],
    /// One for each kind it holds, by ascending kind.
    pub runs: Vec<ScatterRun>,
    pub chunks: Vec<ScatterChunk>,
    pub instances: Vec<ScatterInstance>,
    /// Each instance's stable ID, beside it (see the [module docs](self#stable-ids)): never uploaded.
    pub ids: Vec<u64>,
}

impl Versioned for ScatterSet {
    /// 1: M6 G1a.
    const VERSION: u32 = 1;
}

/// One kind's chunks in a [`ScatterSet`].
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct ScatterRun {
    /// The kind's index in its foliage's kinds.
    pub kind: u32,
    pub first_chunk: u32,
    pub chunk_count: u32,
}

/// One chunk of a kind's instances: those whose roots lie in one [`CHUNK_SIZE`] square of world space.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct ScatterChunk {
    /// Its square's `[x, z]`, in chunks.
    pub coord: [i32; 2],
    /// Around its roots, in metres: a renderer grows it by its kind's mesh at its largest scale.
    pub roots_min: [f32; 3],
    pub roots_max: [f32; 3],
    pub first: u32,
    pub count: u32,
}

/// The chunk a root is in.
#[must_use]
pub fn chunk_of(position: [f32; 3]) -> [i32; 2] {
    [(position[0] / CHUNK_SIZE).floor() as i32, (position[2] / CHUNK_SIZE).floor() as i32]
}

impl ScatterSet {
    pub fn to_cooked(&self) -> Result<AlignedVec, ZoneError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and every value a reader leans on.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedScatterSet, ZoneError> {
        let set = sapphire_serialize::access::<Self>(bytes)?;
        set.validate()?;
        Ok(set)
    }

    /// A set of `placed`, in the cell `coord`, in any order: sorted, chunked and run by kind.
    #[must_use]
    pub fn from_placed(coord: [i32; 2], mut placed: Vec<Placed>) -> Self {
        // A placed set's IDs are unique; the bits make the order total whatever a caller passes.
        let order = |placed: &Placed| {
            let position = placed.instance.position.map(f32::to_bits);
            (placed.kind, chunk_of(placed.instance.position), placed.id, position, placed.instance.packed)
        };
        placed.sort_unstable_by_key(order);
        let mut set = Self { coord, ..Self::default() };
        let mut chunks: BTreeMap<(u32, [i32; 2]), usize> = BTreeMap::new();
        for placed in &placed {
            let key = (placed.kind, chunk_of(placed.instance.position));
            let index = *chunks.entry(key).or_insert_with(|| {
                set.chunks.push(ScatterChunk {
                    coord: key.1,
                    roots_min: placed.instance.position,
                    roots_max: placed.instance.position,
                    first: set.instances.len() as u32,
                    count: 0,
                });
                if set.runs.last().is_none_or(|run| run.kind != placed.kind) {
                    let first_chunk = set.chunks.len() as u32 - 1;
                    set.runs.push(ScatterRun { kind: placed.kind, first_chunk, chunk_count: 0 });
                }
                set.runs.last_mut().expect("just pushed").chunk_count += 1;
                set.chunks.len() - 1
            });
            let chunk = &mut set.chunks[index];
            for axis in 0..3 {
                chunk.roots_min[axis] = chunk.roots_min[axis].min(placed.instance.position[axis]);
                chunk.roots_max[axis] = chunk.roots_max[axis].max(placed.instance.position[axis]);
            }
            chunk.count += 1;
            set.instances.push(placed.instance);
            set.ids.push(placed.id);
        }
        set
    }

    /// A zone's far trees (M6 W16c, the [module docs](self#far-trees)): every plant of `sets` whose kind
    /// `impostor` says has an impostor atlas, with the bytes and the ID it has in its own cell's set, as one set over
    /// the zone's whole ground (its `coord` [0, 0], read by no one). Its order is [`Self::from_placed`]'s, so each
    /// cell's plants of a kind lie in the order they lie in that cell's set.
    ///
    /// # Errors
    ///
    /// When they're more than [`MAX_SET_INSTANCES`].
    pub fn far_trees<'a>(
        sets: impl IntoIterator<Item = &'a ArchivedScatterSet>,
        impostor: impl Fn(u32) -> bool,
    ) -> Result<Self, ZoneError> {
        let mut placed = Vec::new();
        for set in sets {
            placed.extend(set.plants().filter(|plant| impostor(plant.kind)));
        }
        if placed.len() > MAX_SET_INSTANCES {
            let problem = format!(
                "{} trees is more than the {MAX_SET_INSTANCES} a zone's far trees hold",
                placed.len()
            );
            return Err(ZoneError::invalid("foliage: far trees", problem));
        }
        Ok(Self::from_placed([0, 0], placed))
    }
}

/// The part a zone's far trees ([`ScatterSet::far_trees`], M6 W16c) are among its sub-assets: `far trees`. Never
/// changed: its ID is derived from it.
pub const FAR_TREES_PART: &str = "far trees";

impl ArchivedScatterSet {
    /// Each plant it holds, with its kind and its ID, in its order: by kind, then chunk, then ID.
    pub fn plants(&self) -> impl Iterator<Item = Placed> + '_ {
        self.runs.iter().flat_map(move |run| {
            let first = run.first_chunk.to_native() as usize;
            let chunks = &self.chunks[first..first + run.chunk_count.to_native() as usize];
            let kind = run.kind.to_native();
            chunks.iter().flat_map(move |chunk| {
                let start = chunk.first.to_native() as usize;
                (start..start + chunk.count.to_native() as usize).map(move |index| Placed {
                    kind,
                    id: self.ids[index].to_native(),
                    instance: self.instance(index),
                })
            })
        })
    }

    /// Checks everything a reader leans on, whatever wrote these bytes: one ID an instance; runs by ascending
    /// kind sharing out the chunks, and chunks sharing out the instances, exactly and in order; each root
    /// finite and inside its chunk's square and bounds, and each chunk within the grid's coordinates; IDs
    /// strictly rising within a chunk. The set holds no cell size, so whether its chunks lie in its cell `coord`
    /// is the reader's to check, as is whether each kind is one of its foliage's, holding both.
    pub fn validate(&self) -> Result<(), ZoneError> {
        let invalid = |problem: String| ZoneError::invalid("scatter", problem);
        let count = self.instances.len();
        if count > MAX_SET_INSTANCES || self.ids.len() != count {
            return Err(invalid(format!(
                "{count} instances and {} IDs, at most {MAX_SET_INSTANCES}",
                self.ids.len()
            )));
        }
        let mut next_chunk = 0u32;
        let mut previous_kind = None;
        for run in self.runs.iter() {
            let kind = run.kind.to_native();
            if previous_kind.is_some_and(|previous| previous >= kind) || run.chunk_count == 0 {
                return Err(invalid(format!("kind {kind}'s run is out of order or empty")));
            }
            if run.first_chunk.to_native() != next_chunk {
                return Err(invalid(format!("kind {kind}'s chunks don't follow the run before")));
            }
            let first = next_chunk as usize;
            next_chunk = next_chunk
                .checked_add(run.chunk_count.to_native())
                .ok_or_else(|| invalid(format!("kind {kind}'s chunk range overflows")))?;
            let chunks = self
                .chunks
                .get(first..next_chunk as usize)
                .ok_or_else(|| invalid(format!("kind {kind}'s run goes past the chunks")))?;
            let mut previous = None;
            for chunk in chunks {
                let coord = chunk.coord.each_ref().map(|value| value.to_native());
                if previous.is_some_and(|last| last >= coord) {
                    return Err(invalid(format!("kind {kind}'s chunks are out of order")));
                }
                previous = Some(coord);
            }
            previous_kind = Some(kind);
        }
        if next_chunk as usize != self.chunks.len() {
            return Err(invalid(format!("the runs hold {next_chunk} of {} chunks", self.chunks.len())));
        }
        let mut next = 0u32;
        let reach = (MAX_COORDINATE / CHUNK_SIZE) as i32 + 1;
        for (index, chunk) in self.chunks.iter().enumerate() {
            let [x, z] = chunk.coord.each_ref().map(|value| value.to_native());
            let (first, length) = (chunk.first.to_native(), chunk.count.to_native());
            if first != next
                || length == 0
                || !(-reach..=reach).contains(&x)
                || !(-reach..=reach).contains(&z)
            {
                return Err(invalid(format!(
                    "chunk {index} doesn't follow the one before, or is empty or far"
                )));
            }
            let end = first.saturating_add(length);
            if end as usize > count {
                return Err(invalid(format!("chunk {index} runs past the instances")));
            }
            let (min, max) = (
                chunk.roots_min.each_ref().map(|v| v.to_native()),
                chunk.roots_max.each_ref().map(|v| v.to_native()),
            );
            check_position(min).map_err(invalid)?;
            check_position(max).map_err(invalid)?;
            let mut previous_id = None;
            for at in first..end {
                let instance = &self.instances[at as usize];
                let position = instance.position.each_ref().map(|value| value.to_native());
                check_position(position).map_err(invalid)?;
                let inside = (0..3).all(|axis| min[axis] <= position[axis] && position[axis] <= max[axis]);
                if !inside || chunk_of(position) != [x, z] {
                    return Err(invalid(format!("instance {at} lies outside its chunk {index}")));
                }
                let id = self.ids[at as usize].to_native();
                if previous_id.is_some_and(|previous| previous >= id) {
                    return Err(invalid(format!("instance {at}'s ID is out of order in chunk {index}")));
                }
                previous_id = Some(id);
            }
            next = end;
        }
        if next as usize != count {
            return Err(invalid(format!("the chunks hold {next} of {count} instances")));
        }
        Ok(())
    }

    /// How many instances it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.instances.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    /// The instance at `index`, as a plain value.
    #[must_use]
    pub fn instance(&self, index: usize) -> ScatterInstance {
        let instance = &self.instances[index];
        ScatterInstance {
            position: instance.position.each_ref().map(|value| value.to_native()),
            packed: instance.packed.to_native(),
        }
    }
}

/// The part a cell's scatter set is among its zone's sub-assets: `scatter/<x>/<z>`. Never changed: its ID is
/// derived from it.
#[must_use]
pub fn scatter_part(cell: CellCoord) -> String {
    format!("scatter/{}/{}", cell.x, cell.z)
}
