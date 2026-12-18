//! The nature zone's foliage document (M6 G2b, `forest.foliage.ron`), which the zone names: its forest block's
//! trees, cover and grass, which the scatter cook places in each cell the block reaches, in place of W1's tree
//! instances, and (M6 G11) its open meadow's grass and flowers.
//!
//! - **The layers** (M6 G11): the forest block's rectangle (`forest`); the open meadow, the zone less every area
//!   and the fight's clearing (`meadow`); that clearing (`clearing`); and the forest's groves (`groves`), closed
//!   outlines some 60 m across on a jittered grid, none meeting another, a layer a species (`groves_<species>`)
//!   and a band about every grove's edge (`grove_edges`).
//! - **The kinds** are G6a's species at each age the zone's `trees` list (trees, held for the whole zone as its
//!   resident kinds), then G6b's plants: the bush and the fern at both sizes, the two flowers, the two grass
//!   clumps and the meadow's two flowers, which are the field's grass (a grass rule places them, so they are kinds
//!   of their own beside the forest's). G6b's rocks are environment-family props, not field kinds, so they aren't
//!   here. The trees and the grass take their species' `varied` palette (M6 G4b), each plant a little warmer, cooler
//!   or drier than its neighbour.
//! - **The rules:** the trees share W1's forest density (one tree on a square `forest_spacing` a side, on average
//!   over the block). `IN_GROVES` of them stand in their species' groves, so the forest is masses of one species
//!   with glades between (M6 G11), and the rest singly over the block; none within `TRUNK_CLEAR` (2 m) of an
//!   earlier kind's tree, so no two stand inside each other. The cover masses where a wood's does: bushes along the
//!   groves' edges, ferns under their crowns, flowers in the glades, each as clear of the trunks. All keep off the
//!   walks' corridors and the water as W1's scatter did. The rules also keep off the zone's placements and mesh
//!   instances by a metre (M6 G2c): the forest's marker and the meadow's trees at its edges, but not the terrain's
//!   cell meshes, which stand in for its tiles. A footprint is a mesh's whole bounds, so each meadow tree at the
//!   forest's edge leaves a square bare of trees and cover as wide as its crown and that metre about it, by design.
//!   The rocks in the block (M6 W22b's keep-off of W22's outcrops) are backdrop instances, which that keep-off leaves
//!   out, so each rule keeps off each by an [`Avoid::Area`]: a tree by its crown's reach, the cover by a metre.
//!   How dense the cover stands follows the preset's `cover_spacing`: the `budget` preset's 3 m is the densities
//!   below, `ci`'s 6 m a quarter.
//! - **The grass** (M6 W15a, M6 G11) grows about the camera at run time, as dense as the terrain's cover says, so it's
//!   the same on every preset: no cook holds it. It keeps off the walks and the water only, so it grows under the
//!   meadow's trees. The meadow's stands thick, a clump to a little over a square metre and its blades meeting, with
//!   flowers drifting through it; the fight's clearing has short clumps alone, the ground showing between them; the
//!   forest's gathers in its glades. None grows past [`GRASS_SLOPE`], which the terrain's cover eases it out to.
//!
//! The broadleaf's ages shed leaves and the blossom's petals (M6 G5, a kind's `shed`); the conifer and the willow shed
//! nothing.
//!
//! - **The walls** (M6 G10): G10's vine, hung by two wall strokes on the forest's marker stone (the stone block at
//!   its middle, beside the `forest` walk): its long variant across the east face the walk comes from, its short
//!   one across its −Z face, toward the walk, each stroke along the stone's top edge so the vines drape its
//!   faces. The strokes are painted here as the editor paints them (`sapphire_zone::foliage::wall::paint`), on the
//!   stone's box, so the document holds the vines' points, never a hand-edited file.
//!
//! Trees have no trunk: a species' spec names no trunk radius, and W1's trees collided with nothing, so the
//! simulation half is the same either way.

use sapphire_zone::foliage::wall::{self, FacePoint, WallBrush};
use sapphire_zone::foliage::{
    Avoid, Cluster, FoliageDocument, FoliageKind, FoliageLayer, FoliageModel, FoliageRule, GrassRule, Shed,
    WallStroke,
};

use sapphire_synthetic_zone::nature::Rock;
use sapphire_synthetic_zone::nature::land::{seed, unit};
use sapphire_zone::ZoneShape;

use super::{BenchNature, NatureScale, ROCK_CLEAR, ROCK_CROWN, WATER_CLEAR};
use crate::bench::{asset_id, cover, trees};

/// The document's file, in the part's output.
pub const FOREST: &str = "forest.foliage.ron";

/// The layer of the forest block, of the open meadow and of the fight's clearing in it (M6 G11).
const FOREST_GROUND: &str = "forest";
const MEADOW: &str = "meadow";
const CLEARING: &str = "clearing";

/// Their indices, which the terrain's cover names (M6 W15a).
pub const FOREST_LAYER: u8 = 0;
pub const MEADOW_LAYER: u8 = 1;
pub const CLEARING_LAYER: u8 = 2;

/// The steepest ground the grass grows on, in degrees (M6 G11): the terrain's cover has thinned it to nothing by
/// there (`grass_slope`).
pub const GRASS_SLOPE: f32 = 32.0;

/// The layer of the band about every grove's edge (M6 G11).
const GROVE_EDGES: &str = "grove_edges";

/// The palette the trees and the grass take (M6 G4b), their species' second.
const PALETTE: &str = "varied";

/// The share of the forest's trees that stand in its groves (M6 G11).
pub(super) const IN_GROVES: f32 = 0.85;

/// The groves' grid: one to a square this many metres a side, the ground between them glades.
const GROVE_SPACING: f32 = 92.0;

/// A tree's scale in a grove, a canopy over its edge, and standing singly.
const GROVE_SCALE: [f32; 2] = [1.0, 1.45];
const LONE_SCALE: [f32; 2] = [0.8, 1.2];

/// How much of a grove its species' trees fill, for the closest two of a kind may stand: a rule's spacing is the side
/// of the square its density gives a tree, times the root of this: a rule's candidates stand one to a square of
/// twice its spacing, so four fifths of them are kept.
const GROVE_FILL: f32 = 0.2;

/// A grove's least and greatest reach from its middle, in metres, and half the width of the band about its edge.
const GROVE_REACH: [f32; 2] = [18.0, 34.0];
const GROVE_EDGE: f32 = 4.0;

/// G6b's plants the forest places, by species and variant, each a rule's, with the layer it masses on ([`GROVES`],
/// every grove's): plants a hundred square metres there at the `budget` preset's density, and the closest two stand.
const COVER: [(&str, &str, &str, f32, f32); 6] = [
    ("bush", "small", GROVE_EDGES, 5.0, 2.0),
    ("bush", "large", GROVE_EDGES, 2.5, 3.0),
    ("fern", "small", GROVES, 9.0, 1.0),
    ("fern", "large", GROVES, 4.5, 1.5),
    ("daisy", "clump", FOREST_GROUND, 2.0, 0.75),
    ("starflower", "clump", FOREST_GROUND, 2.0, 0.75),
];

/// In [`COVER`], every species' groves' layers at once.
const GROVES: &str = "groves";

/// The grass rules (M6 G11): each a species' clump on a layer, as a kind of its own name, clumps a square metre under
/// full cover, its patches ([`Cluster`]'s scale and contrast) and its scale.
const GRASS: [GrassStand; 7] = [
    // Over the glades and between the groves.
    GrassStand::new("meadow_grass", "meadow_grass_clump", FOREST_GROUND, 0.5, (20.0, 0.9), [0.7, 1.1]),
    GrassStand::new("tall_grass", "tall_grass_clump", FOREST_GROUND, 0.06, (20.0, 0.9), [0.8, 1.2]),
    // The open meadow, whose patches are the terrain's cover's.
    GrassStand::new("meadow_grass", "meadow_grass_clump", MEADOW, 1.25, (46.0, 0.2), [0.75, 1.25]),
    GrassStand::new("tall_grass", "tall_grass_clump", MEADOW, 0.14, (30.0, 0.8), [0.8, 1.15]),
    GrassStand::new("daisy", "meadow_daisy", MEADOW, 0.28, (26.0, 1.0), [1.5, 2.0]),
    GrassStand::new("starflower", "meadow_starflower", MEADOW, 0.22, (19.0, 1.0), [1.6, 2.0]),
    // The fight's clearing: short grass alone, under a body's knee, so its feet and what lies on the ground read.
    GrassStand::new("meadow_grass", "meadow_grass_clump", CLEARING, 2.4, (7.0, 0.5), [0.5, 0.65]),
];

/// A row of [`GRASS`].
struct GrassStand {
    species: &'static str,
    kind: &'static str,
    layer: &'static str,
    per_m2: f32,
    patches: (f32, f32),
    scale: [f32; 2],
}

impl GrassStand {
    const fn new(
        species: &'static str,
        kind: &'static str,
        layer: &'static str,
        per_m2: f32,
        patches: (f32, f32),
        scale: [f32; 2],
    ) -> Self {
        Self { species, kind, layer, per_m2, patches, scale }
    }
}

/// G10's vine hung on the forest's marker stone, by variant: the face's outward normal in X and Z, and the metres
/// between two vines along the stroke.
const WALLS: [(&str, [f32; 2], f32); 2] = [("long", [1.0, 0.0], 0.6), ("short", [0.0, -1.0], 0.9)];

/// The marker stone's half extents (`marker_prefab`'s box: 2 m wide, 3 m tall, its foot on the ground).
const MARKER_HALF: [f32; 3] = [1.0, 1.5, 1.0];

/// The `cover_spacing` the cover's densities above are for.
const DENSITY_SPACING: f32 = 3.0;

/// How far across the ground a tree keeps from another kind's, and the cover from every tree: no species' spec
/// names a trunk radius, and 2 m clears the widest trunk the trees are drawn with.
const TRUNK_CLEAR: f32 = 2.0;

/// How far across the ground every plant keeps from the zone's placements and mesh instances (M6 G2c): the
/// forest's marker, and the meadow's trees at its edges. The terrain's cell meshes stand in for its
/// tiles, so they're the ground, not kept off.
const PLACEMENT_CLEAR: f32 = 1.0;

/// How tall a rock's clearing stands either way of its foot, in metres (M6 W22b): an ellipsoid this tall about it holds
/// its circle to within a few millimetres at any root the land's 20 m of relief about a rock puts in it.
const ROCK_COLUMN: f32 = 1000.0;

/// What falls from a species' canopy (M6 G5), the same at each of its ages: the broadleaf's leaves and the blossom's
/// petals, in its leaves' fill (`bench/trees/species/`), 1.5 a second from each chunk of a kind's trees near the
/// camera on Desktop-High (a tier's rate falls with its cap, `sapphire_world::shed::leaf_budget`), so with each
/// living its fall of a few seconds the chunks near the camera keep a little under half of each tier's cap of them
/// falling and a gust or a blow has room to raise it, and a handful shaken loose by a blow. The conifer and the
/// willow shed nothing.
fn shed(species: &str) -> Option<Shed> {
    let (effect, per_second, burst, fill) = match species {
        "broadleaf" => ("falling_leaf", 1.5, 8, "#80b45e"),
        "blossom" => ("petal", 1.5, 10, "#f4b6c8"),
        _ => return None,
    };
    // The effect multiplies the same linear-light tint as the canopy atlas.
    let color = Some(crate::tree::color(fill).expect("a species fill").to_array());
    Some(Shed { effect: effect.to_owned(), per_second, burst, color })
}

/// A grove of the forest (M6 G11): a closed outline of eight corners about its middle, which trees of one species
/// fill.
pub(super) struct Grove {
    pub middle: [f32; 2],
    /// Its corners' reaches from its middle, in metres, an eighth of a turn apart.
    pub reaches: [f32; 8],
    /// Its species' place in the zone's `trees`.
    pub species: usize,
}

impl Grove {
    /// Its outline, `by` metres out (in, negative).
    pub fn outline(&self, by: f32) -> Vec<[f32; 2]> {
        (self.reaches.iter().zip(sapphire_synthetic_zone::DIRECTIONS.iter().step_by(2)))
            .map(|(reach, [x, z])| [self.middle[0] + x * (reach + by), self.middle[1] + z * (reach + by)])
            .collect()
    }

    /// The ground inside it, in square metres.
    fn area(&self) -> f32 {
        let outline = self.outline(0.0);
        let corner = |index: usize| outline[index % outline.len()];
        let twice =
            |index: usize| corner(index)[0] * corner(index + 1)[1] - corner(index + 1)[0] * corner(index)[1];
        (0..outline.len()).map(twice).sum::<f32>().abs() / 2.0
    }
}

/// The forest's groves (M6 G11): one to a square of [`GROVE_SPACING`] over each forest area, jittered within it so that
/// no two meet, with the bands about their edges, and none leaves the area; each of one of the zone's species in turn
/// by a roll, every one the same on every machine and preset.
pub(super) fn groves(nature: &BenchNature) -> Vec<Grove> {
    let mut groves = Vec::new();
    for area in nature.areas.iter().filter(|area| area.forest) {
        let land = area.land();
        let count = [0, 1].map(|axis| ((land.max[axis] - land.min[axis]) / GROVE_SPACING).floor() as u32);
        for (row, column) in (0..count[1]).flat_map(|row| (0..count[0]).map(move |column| (row, column))) {
            let roll = |salt: u32| unit(seed(&[0x6772_6f76, column, row, salt]));
            let side = [0, 1].map(|axis| (land.max[axis] - land.min[axis]) / count[axis] as f32);
            // Small groves and large, each a little out of round.
            let size = GROVE_REACH[0] + (GROVE_REACH[1] - GROVE_REACH[0]) * roll(2);
            let reaches: [f32; 8] =
                std::array::from_fn(|corner| size * (0.7 + 0.3 * roll(corner as u32 + 3)));
            let farthest = reaches.iter().copied().fold(0.0, f32::max);
            let slack = [0, 1].map(|axis| side[axis] / 2.0 - farthest - GROVE_EDGE);
            let middle = [0, 1].map(|axis| {
                let square = [column, row][axis] as f32 + 0.5;
                land.min[axis] + square * side[axis] + (roll(axis as u32) * 2.0 - 1.0) * slack[axis]
            });
            let species = (seed(&[0x6b69_6e64, column, row]) % nature.trees.len() as u32) as usize;
            groves.push(Grove { middle, reaches, species });
        }
    }
    groves
}

/// The corners of the rectangle from `min` to `max`.
fn rectangle([x0, z0]: [f32; 2], [x1, z1]: [f32; 2]) -> Vec<[f32; 2]> {
    vec![[x0, z0], [x1, z0], [x1, z1], [x0, z1]]
}

/// The zone's foliage document at `scale`, the same on every cook.
pub fn document(nature: &BenchNature, scale: NatureScale) -> FoliageDocument {
    let rectangle_of = |area: &super::Area| rectangle(area.land().min, area.land().max);
    let forest: Vec<_> = nature.areas.iter().filter(|area| area.forest).map(rectangle_of).collect();
    let forest_area: f32 = (nature.areas.iter().filter(|area| area.forest))
        .map(|area| (area.land().max[0] - area.land().min[0]) * (area.land().max[1] - area.land().min[1]))
        .sum();
    // The meadow is the zone less its areas and the fight's clearing: an outline inside another is a hole.
    let [half_x, half_z] = sapphire_synthetic_zone::nature::HALF_EXTENT;
    let (middle, flat) =
        (sapphire_synthetic_zone::nature::CLEARING, sapphire_synthetic_zone::nature::FLAT_HALF);
    let clearing = rectangle(middle.map(|at| at - flat), middle.map(|at| at + flat));
    let meadow = std::iter::once(rectangle([-half_x, -half_z], [half_x, half_z]))
        .chain(nature.areas.iter().map(rectangle_of))
        .chain([clearing.clone()])
        .collect();
    let groves = groves(nature);
    let grove_layer = |species: &str| format!("groves_{species}");
    let mut layers = vec![
        FoliageLayer { name: FOREST_GROUND.to_owned(), outlines: forest },
        FoliageLayer { name: MEADOW.to_owned(), outlines: meadow },
        FoliageLayer { name: CLEARING.to_owned(), outlines: vec![clearing] },
        FoliageLayer {
            name: GROVE_EDGES.to_owned(),
            outlines: groves
                .iter()
                .flat_map(|grove| [grove.outline(GROVE_EDGE), grove.outline(-GROVE_EDGE)])
                .collect(),
        },
    ];
    for (index, kind) in nature.trees.iter().enumerate() {
        let outlines: Vec<_> =
            (groves.iter().filter(|grove| grove.species == index)).map(|grove| grove.outline(0.0)).collect();
        layers.push(FoliageLayer { name: grove_layer(&kind.species), outlines });
    }
    let every_grove: Vec<String> = nature.trees.iter().map(|kind| grove_layer(&kind.species)).collect();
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
    let cover_kind = |name: &str, species: &str, variant: &str, palette: Option<String>| FoliageKind {
        name: name.to_owned(),
        model: FoliageModel::Cover(asset_id(cover::PART, &format!("{species}/{species}_{variant}.glb"))),
        trunk: None,
        impostor: false,
        shed: None,
        palette,
    };
    let tree_names: Vec<String> = (nature.trees.iter())
        .flat_map(|kind| kind.ages.iter().map(|age| format!("{}_{age}", kind.species)))
        .collect();
    // Each rock in the block (M6 W22b) is a backdrop instance, which no rule's keep-off of the zone's instances sees,
    // so every rule keeps off it by a clearing: a tree by its crown's reach, the cover by a metre.
    let rocks: Vec<&Rock> = (sapphire_synthetic_zone::nature::ROCKS.iter())
        .filter(|rock| {
            nature.areas.iter().filter(|area| area.forest).any(|area| {
                let land = area.land();
                let outside = [0, 1].map(|axis| {
                    (land.min[axis] - rock.at[axis]).max(rock.at[axis] - land.max[axis]).max(0.0)
                });
                (outside[0] * outside[0] + outside[1] * outside[1]).sqrt() < rock.width / 2.0 + ROCK_CROWN
            })
        })
        .collect();
    let rocks_off = |clear: f32| {
        rocks.iter().map(move |rock| Avoid::Area {
            position: [rock.at[0], rock.foot(), rock.at[1]],
            shape: ZoneShape::Ellipsoid {
                radii: [rock.width / 2.0 + clear, ROCK_COLUMN, rock.width / 2.0 + clear],
                yaw: 0.0,
            },
        })
    };
    let clear_of = |kinds: &[String], rock_clear: f32| {
        let trees =
            (!kinds.is_empty()).then(|| Avoid::Kinds { kinds: kinds.to_vec(), distance: TRUNK_CLEAR });
        avoid.iter().cloned().chain(trees).chain(rocks_off(rock_clear)).collect::<Vec<_>>()
    };
    // One tree a square `forest_spacing` a side over the block, shared evenly by every kind.
    let per_100m2 = 100.0 / (scale.forest_spacing * scale.forest_spacing * tree_names.len() as f32);
    for (species, kind) in nature.trees.iter().enumerate() {
        let groves_area: f32 = groves.iter().filter(|grove| grove.species == species).map(Grove::area).sum();
        for age in &kind.ages {
            let index = kinds.len();
            let name = tree_names[index].clone();
            let mesh = asset_id(trees::PART, &format!("{0}/{0}_{age}.glb", kind.species));
            kinds.push(FoliageKind {
                name: name.clone(),
                model: FoliageModel::Tree(mesh),
                trunk: None,
                shed: shed(&kind.species),
                impostor: kind.impostors.contains(age),
                palette: Some(PALETTE.to_owned()),
            });
            let mut stand = |name: String, on: String, per_100m2: f32, spacing: f32, scale: [f32; 2]| {
                rules.push(FoliageRule {
                    name,
                    kind: tree_names[index].clone(),
                    on: vec![on],
                    per_100m2,
                    spacing,
                    slope_degrees: [0.0, 35.0],
                    height: None,
                    cluster: None,
                    avoid: clear_of(&tree_names[..index], ROCK_CROWN),
                    scale,
                    seed: index as u32,
                });
            };
            // In its species' groves, as close as the preset's density there lets it stand; then singly.
            if groves_area > 0.0 {
                let dense = per_100m2 * IN_GROVES * forest_area / groves_area;
                let spacing = (GROVE_FILL * 100.0 / dense).sqrt().min(scale.forest_spacing / 2.0);
                stand(format!("{name}_grove"), grove_layer(&kind.species), dense, spacing, GROVE_SCALE);
            }
            let alone = per_100m2 * (1.0 - IN_GROVES);
            stand(name, FOREST_GROUND.to_owned(), alone, scale.forest_spacing / 2.0, LONE_SCALE);
        }
    }
    let ratio = DENSITY_SPACING / scale.cover_spacing;
    let density = ratio * ratio;
    for (species, variant, on, per_100m2, spacing) in COVER {
        let name = format!("{species}_{variant}");
        kinds.push(cover_kind(&name, species, variant, None));
        rules.push(FoliageRule {
            name: name.clone(),
            kind: name,
            on: if on == GROVES { every_grove.clone() } else { vec![on.to_owned()] },
            per_100m2: per_100m2 * density,
            spacing,
            slope_degrees: [0.0, 40.0],
            height: None,
            cluster: Some(Cluster { scale: 13.0, contrast: 0.8 }),
            avoid: clear_of(&tree_names, ROCK_CLEAR),
            scale: [0.8, 1.25],
            seed: 0,
        });
    }
    let grass = GRASS
        .into_iter()
        .map(|stand| {
            let GrassStand { species, kind, layer, per_m2, patches: (scale, contrast), scale: size } = stand;
            if kinds.iter().all(|held| held.name != kind) {
                // The blades vary; a flower keeps its colours.
                let palette = species.ends_with("_grass").then(|| PALETTE.to_owned());
                kinds.push(cover_kind(kind, species, "clump", palette));
            }
            GrassRule {
                name: format!("{layer}_{species}"),
                kind: kind.to_owned(),
                on: vec![layer.to_owned()],
                per_m2,
                slope_degrees: [0.0, GRASS_SLOPE],
                height: None,
                cluster: Some(Cluster { scale, contrast }),
                avoid: grass_avoid.clone(),
                scale: size,
                seed: 0,
            }
        })
        .collect();
    let mut walls = Vec::new();
    for area in nature.areas.iter().filter(|area| area.forest) {
        let middle = area.middle();
        let foot = [middle[0], sapphire_synthetic_zone::nature::land::height(middle), middle[1]];
        for (variant, [x, z], spacing) in WALLS {
            let name = format!("vine_{variant}");
            if kinds.iter().all(|kind| kind.name != name) {
                kinds.push(cover_kind(&name, "vine", variant, None));
            }
            // Along the face's top edge, a hand's width in front of it, looking at it.
            let top = foot[1] + 2.0 * MARKER_HALF[1] - 0.05;
            let out = [foot[0] + x * (MARKER_HALF[0] + 0.5), foot[2] + z * (MARKER_HALF[2] + 0.5)];
            let along = [z * (MARKER_HALF[0] - 0.1), x * (MARKER_HALF[2] - 0.1)];
            let brush = WallBrush {
                from: [out[0] - along[0], top, out[1] - along[1]],
                to: [out[0] + along[0], top, out[1] + along[1]],
                toward: [-x, 0.0, -z],
                spacing,
            };
            let face = |from: [f32; 3], toward: [f32; 3], reach: f32| marker_face(foot, from, toward, reach);
            let vines =
                wall::paint(&face, &brush).expect("the marker's strokes are within a stroke's bounds");
            walls.push(WallStroke { name: format!("{}_{name}", area.name), kind: name, vines });
        }
    }
    FoliageDocument { kinds, layers, rules, grass, strokes: Vec::new(), walls }
}

/// Where a cast from `from` along `along` within `reach` first meets the marker stone standing on `foot`: the box's
/// face it enters by, and that face's outward normal. The slab test, on the four operations alone.
fn marker_face(foot: [f32; 3], from: [f32; 3], along: [f32; 3], reach: f32) -> Option<FacePoint> {
    let center = [foot[0], foot[1] + MARKER_HALF[1], foot[2]];
    let (mut enter, mut leave, mut axis) = (0.0f32, reach, None);
    for i in 0..3 {
        let (low, high) = (center[i] - MARKER_HALF[i], center[i] + MARKER_HALF[i]);
        if along[i] == 0.0 {
            if !(low..=high).contains(&from[i]) {
                return None;
            }
            continue;
        }
        let (a, b) = ((low - from[i]) / along[i], (high - from[i]) / along[i]);
        let (near, far) = if a < b { (a, b) } else { (b, a) };
        if near > enter {
            enter = near;
            axis = Some(i);
        }
        leave = leave.min(far);
    }
    let axis = axis.filter(|_| enter <= leave)?;
    let mut normal = [0.0; 3];
    normal[axis] = if along[axis] > 0.0 { -1.0 } else { 1.0 };
    Some(FacePoint { position: std::array::from_fn(|i| from[i] + along[i] * enter), normal })
}
