//! The nature zone's forest (M6 G2b): its forest block's trees, cover and grass as a foliage document
//! (`forest.foliage.ron`), which the zone names and the scatter cook places in each cell the block reaches, in
//! place of W1's tree instances.
//!
//! - **The layer** is each forest area's rectangle (`forest`).
//! - **The kinds** are G6a's species at each age the zone's `trees` list (trees, held for the whole zone as its
//!   resident kinds), then G6b's plants: the bush and the fern at both sizes, the two flowers, and the two grass
//!   clumps, which are the field's grass (a grass rule places them). G6b's rocks are environment-family props, not
//!   field kinds, so they aren't here.
//! - **The rules:** each tree kind a share of W1's forest density (one tree on a square `forest_spacing` a side,
//!   on average), no two of a kind nearer than half that, and none within `TRUNK_CLEAR` (2 m) of an earlier
//!   kind's tree, so no two stand inside each other; the cover under them, as clear of their trunks; and the grass
//!   after every rule. All keep off the walks' corridors and the water as W1's scatter did. The rules also keep
//!   off the zone's placements and mesh instances by a metre (M6 G2c): the forest's marker and the meadow's
//!   trees and tufts at its edges, but not the terrain's cell meshes, which stand in for its tiles. A
//!   footprint is a mesh's whole bounds, so each meadow tree at the forest's edge leaves a square bare of
//!   trees and cover as wide as its crown and that metre about it, by design; the grass, placed at run time
//!   (M6 W15a), keeps off the walks and the water only, so it grows under them. How dense the cover and grass
//!   stand follows the preset's `grass_spacing`: the `budget` preset's 3 m is the densities below, `ci`'s 6 m a
//!   quarter.
//!
//! The broadleaf's ages shed leaves and the blossom's petals (M6 G5, a kind's `shed`); the conifer and the willow shed
//! nothing.
//!
//! Trees have no trunk: a species' spec names no trunk radius, and W1's trees collided with nothing, so the
//! simulation half is the same either way.

use sapphire_zone::foliage::{
    Avoid, Cluster, FoliageDocument, FoliageKind, FoliageLayer, FoliageModel, FoliageRule, GrassRule, Shed,
};

use super::{BenchNature, NatureScale, WATER_CLEAR};
use crate::bench::{asset_id, cover, trees};

/// The document's file, in the part's output.
pub const FOREST: &str = "forest.foliage.ron";

/// The layer the forest's rules place on.
const LAYER: &str = "forest";

/// Its one layer's index, which the terrain's cover names over the forest block (M6 W15a).
pub const GRASS_LAYER: u8 = 0;

/// G6b's plants the forest places, by species and variant, each a rule's: plants a hundred square metres at the
/// `budget` preset's density, and the closest two stand.
const COVER: [(&str, &str, f32, f32); 6] = [
    ("bush", "small", 1.0, 2.0),
    ("bush", "large", 0.5, 3.0),
    ("fern", "small", 3.0, 1.0),
    ("fern", "large", 1.5, 1.5),
    ("daisy", "clump", 2.0, 0.75),
    ("starflower", "clump", 2.0, 0.75),
];

/// G6b's grass clumps, by species: clumps a square metre at the `budget` preset's density.
const GRASS: [(&str, f32); 2] = [("meadow_grass", 0.25), ("tall_grass", 0.05)];

/// The `grass_spacing` the densities above are for.
const DENSITY_SPACING: f32 = 3.0;

/// How far across the ground a tree keeps from another kind's, and the cover from every tree: no species' spec
/// names a trunk radius, and 2 m clears the widest trunk the trees are drawn with.
const TRUNK_CLEAR: f32 = 2.0;

/// How far across the ground every plant keeps from the zone's placements and mesh instances (M6 G2c): the
/// forest's marker, and the meadow's trees and tufts at its edges. The terrain's cell meshes stand in for its
/// tiles, so they're the ground, not kept off.
const PLACEMENT_CLEAR: f32 = 1.0;

/// What falls from a species' canopy (M6 G5), the same at each of its ages: the broadleaf's leaves and the blossom's
/// petals, in its leaves' fill (`bench/trees/species/`), 1.5 a second from each chunk of a kind's trees near the
/// camera on Desktop-High (a tier's rate falls with its cap, `sapphire_world::shed::leaf_budget`), so with each
/// living its fall of a few seconds the chunks near the camera keep a little under half of each tier's cap of them
/// falling and a gust or a blow has room to raise it, and a handful shaken loose by a blow. The conifer and the
/// willow shed nothing.
fn shed(species: &str) -> Option<Shed> {
    let (effect, per_second, burst, fill) = match species {
        "broadleaf" => ("falling_leaf", 1.5, 8, 0x6f_a8_4e),
        "blossom" => ("petal", 1.5, 10, 0xf4_b6_c8),
        _ => return None,
    };
    let channel = |shift: u32| ((fill >> shift) & 0xff) as f32 / 255.0;
    let color = Some([channel(16), channel(8), channel(0)]);
    Some(Shed { effect: effect.to_owned(), per_second, burst, color })
}

/// The forest block's foliage document at `scale`, the same on every cook.
pub fn document(nature: &BenchNature, scale: NatureScale) -> FoliageDocument {
    let outlines = (nature.areas.iter().filter(|area| area.forest))
        .map(|area| {
            let land = area.land();
            let ([x0, z0], [x1, z1]) = (land.min, land.max);
            vec![[x0, z0], [x1, z0], [x1, z1], [x0, z1]]
        })
        .collect();
    let corridors: Vec<String> =
        nature.walks.iter().filter(|walk| walk.corridor).map(|walk| walk.name.clone()).collect();
    // The grass keeps off the walks and the water only: it is placed at run time, and the placements'
    // footprints are the cook's alone (M6 W15a). The rules keep off the placements too (M6 G2c).
    let grass_avoid = vec![
        Avoid::Splines { names: corridors, distance: nature.corridor },
        Avoid::Water { distance: WATER_CLEAR },
    ];
    let avoid: Vec<Avoid> =
        (grass_avoid.iter().cloned()).chain([Avoid::Placements { distance: PLACEMENT_CLEAR }]).collect();
    let mut kinds = Vec::new();
    let mut rules = Vec::new();
    let tree_kinds: Vec<(String, String)> = (nature.trees.iter())
        .flat_map(|kind| kind.ages.iter().map(|age| (kind.species.clone(), age.clone())))
        .collect();
    // One tree a square `forest_spacing` a side, shared by every kind.
    let per_100m2 = 100.0 / (scale.forest_spacing * scale.forest_spacing * tree_kinds.len() as f32);
    let tree_names: Vec<String> =
        tree_kinds.iter().map(|(species, age)| format!("{species}_{age}")).collect();
    let clear_of = |kinds: &[String]| {
        let trees =
            (!kinds.is_empty()).then(|| Avoid::Kinds { kinds: kinds.to_vec(), distance: TRUNK_CLEAR });
        avoid.iter().cloned().chain(trees).collect::<Vec<_>>()
    };
    for (index, (species, age)) in tree_kinds.iter().enumerate() {
        let name = tree_names[index].clone();
        let mesh = asset_id(trees::PART, &format!("{species}/{species}_{age}.glb"));
        let shed = shed(species);
        let impostor =
            nature.trees.iter().any(|kind| kind.species == *species && kind.impostors.contains(age));
        kinds.push(FoliageKind {
            name: name.clone(),
            model: FoliageModel::Tree(mesh),
            trunk: None,
            shed,
            impostor,
        });
        rules.push(FoliageRule {
            name: name.clone(),
            kind: name,
            on: vec![LAYER.to_owned()],
            per_100m2,
            spacing: scale.forest_spacing / 2.0,
            slope_degrees: [0.0, 35.0],
            height: None,
            cluster: None,
            avoid: clear_of(&tree_names[..index]),
            scale: [0.85, 1.15],
            seed: index as u32,
        });
    }
    let ratio = DENSITY_SPACING / scale.grass_spacing;
    let density = ratio * ratio;
    let cluster = Some(Cluster { scale: 24.0, contrast: 0.6 });
    for (species, variant, per_100m2, spacing) in COVER {
        let name = format!("{species}_{variant}");
        let mesh = asset_id(cover::PART, &format!("{species}/{species}_{variant}.glb"));
        kinds.push(FoliageKind {
            name: name.clone(),
            model: FoliageModel::Cover(mesh),
            trunk: None,
            impostor: false,
            shed: None,
        });
        rules.push(FoliageRule {
            name: name.clone(),
            kind: name,
            on: vec![LAYER.to_owned()],
            per_100m2: per_100m2 * density,
            spacing,
            slope_degrees: [0.0, 40.0],
            height: None,
            cluster,
            avoid: clear_of(&tree_names),
            scale: [0.8, 1.25],
            seed: 0,
        });
    }
    let grass = GRASS
        .into_iter()
        .map(|(species, per_m2)| {
            let name = format!("{species}_clump");
            let mesh = asset_id(cover::PART, &format!("{species}/{name}.glb"));
            kinds.push(FoliageKind {
                name: name.clone(),
                model: FoliageModel::Cover(mesh),
                trunk: None,
                impostor: false,
                shed: None,
            });
            GrassRule {
                name: name.clone(),
                kind: name,
                on: vec![LAYER.to_owned()],
                per_m2: per_m2 * density,
                slope_degrees: [0.0, 45.0],
                height: None,
                cluster,
                avoid: grass_avoid.clone(),
                scale: [0.8, 1.3],
                seed: 0,
            }
        })
        .collect();
    FoliageDocument {
        kinds,
        layers: vec![FoliageLayer { name: LAYER.to_owned(), outlines }],
        rules,
        grass,
        strokes: Vec::new(),
        walls: Vec::new(),
    }
}
