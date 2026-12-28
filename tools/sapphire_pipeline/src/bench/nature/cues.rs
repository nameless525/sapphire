//! The nature zone's scale cues (M6 W22b): things of a known size beside the walks, so a 1.7 m body reads against
//! the land's scale. Each is an assembly the generator writes, placed on the land and merged into its cell, so the
//! cues cost their cells' meshes and no draw of their own but their slots', and stand on every tier.
//!
//! - **Two ruins** of the town's builtins in the rock ground's stone: a broken wall (a `#wall` with a moon window
//!   and, past a gap, the stump of its next length, rubble at their feet) beside the valley walk, and a fallen arch
//!   (a `#wall` holding a moon gate, a `#column` beside it and the stump of its pair, their lintel and the pair's
//!   shaft lying on the ground) beside the trail west of the frozen pond. Each stands beside a leg of its walk, turned
//!   [`RUIN_FACING`] off it so its face, the window or the gate, is seen from the walk's approach, on the
//!   flattest ground of a few spots either side ([`ruin_spot`]), its foot at the ground's lowest under it.
//! - **Three fence runs** of weathered wood, a post every [`FENCE_SPAN`] metres and two rails between, along two legs
//!   of the nature walk across the meadow (one the `terrain-nature-*` goldens see from the player's start) and on the
//!   coast's dunes east of the coast walk. A post is left out where it would stand within a metre of a walk's rail,
//!   [`LAMP_CLEAR`] of a lamp's light or post, a metre of a rock or by the water, and a rail runs between two posts
//!   that stand; each rail is pitched to meet the next post at its height.
//!
//! Every cue clears every walk's rail by a metre (the row's rule) and the lamps' spots (M6 V10c's), and the meadow's
//! trees keep [`CUE_TREE_CLEAR`] off them. None has a collider: no walk meets one.

use std::collections::BTreeMap;

use sapphire_assets::AssetId;
use sapphire_math::det;
use sapphire_synthetic_zone::nature::land::distance;
use sapphire_zone::document::Placement;

use sapphire_assets::material::EnvironmentMaterial;

use super::{
    BenchNature, LAMP_POST_OUT, Land, PART, Piece, ROCK_CLEAR, WATER_CLEAR, WalkLamp, boxes_assembly,
    from_polyline, from_rocks, on_the_clearing,
};
use crate::bench::{Source, asset_id, document_bytes};
use crate::material::MaterialSettings;
use crate::meta::{ImportSettings, MeshSettings};

/// The broken wall and the fallen arch, and the fence's post and rails, in the part's output.
pub const RUIN_WALL_PREFAB: &str = "prefabs/ruin_wall.assembly.ron";
pub const RUIN_ARCH_PREFAB: &str = "prefabs/ruin_arch.assembly.ron";
pub const FENCE_POST_PREFAB: &str = "prefabs/fence_post.assembly.ron";
pub const FENCE_RAILS_PREFAB: &str = "prefabs/fence_rails.assembly.ron";
/// The fences' weathered wood.
const WOOD_MATERIAL: &str = "materials/fence_wood.material.ron";

/// How far every cue keeps from every walk's rail, in metres: the row's metre.
pub const CUE_CLEAR: f32 = 1.0;
/// How far a cue keeps from a walk lamp's light and its post, across the ground, in metres: a lamp's footing and a
/// margin, so a lamp's pool and post stand clear of every cue.
pub const LAMP_CLEAR: f32 = 1.5;
/// How far the meadow's trees keep from a cue, in metres: a trunk and a little room, so no tree stands in a fence.
pub const CUE_TREE_CLEAR: f32 = 3.0;
/// Metres between two fence posts.
pub const FENCE_SPAN: f32 = 2.5;
/// How far under the ground's lowest under a ruin its foot stands, in metres, so no gap shows under its plinth.
const RUIN_SINK: f32 = 0.1;

/// How far a ruin is turned off its leg, in degrees (as M6 W22b's review asked): its end nearer the walk's approach
/// swung away from the walk, so its face looks back up the leg and a walker coming down it sees the window or the gate
/// rather than the wall's edge.
const RUIN_FACING: f32 = 30.0;

/// A ruin the zone stands: its prefab, the walk and leg it stands beside, and its size along the leg and across it,
/// in metres (its assembly's extent, a little over).
struct RuinSite {
    prefab: &'static str,
    walk: &'static str,
    leg: usize,
    size: [f32; 2],
}

const RUINS: [RuinSite; 2] = [
    // Beside the valley walk's third leg, from its pool down to its floor.
    RuinSite { prefab: RUIN_WALL_PREFAB, walk: "valley", leg: 2, size: [8.0, 2.4] },
    // Beside the trail's long leg north (−Z to +Z) west of the frozen pond.
    RuinSite { prefab: RUIN_ARCH_PREFAB, walk: "trail", leg: 3, size: [7.6, 3.2] },
];

/// A fence run: the walk and leg it follows, from and to what share of the leg, on which side (1 the walk's left,
/// −1 its right) and how far out, in metres.
struct FenceRun {
    walk: &'static str,
    leg: usize,
    along: [f32; 2],
    side: f32,
    out: f32,
}

const FENCES: [FenceRun; 3] = [
    // The nature walk across the meadow north of the lake, on its west.
    FenceRun { walk: "walk", leg: 2, along: [0.25, 0.8], side: -1.0, out: 5.0 },
    // Its leg down toward the clearing, on its west, ending short of the clearing's ground: in the player's view
    // from the start.
    FenceRun { walk: "walk", leg: 6, along: [0.0, 0.45], side: -1.0, out: 5.0 },
    // The coast's dunes, east of the coast walk toward the sea.
    FenceRun { walk: "coast", leg: 0, along: [0.366, 0.446], side: 1.0, out: 8.0 },
];

/// A ruin where it stands: its prefab, its foot, its turn about +Y in degrees, and the radius its pieces stand in.
pub struct Ruin {
    pub prefab: &'static str,
    pub at: [f32; 3],
    pub turn: f32,
    pub reach: f32,
    /// The highest and lowest ground under it, in metres.
    pub ground: [f32; 2],
}

/// The zone's cues: its ruins, and each fence run's posts, where each that stands stands `(x, z)`.
pub struct Cues {
    pub ruins: Vec<Ruin>,
    pub fences: Vec<Vec<Option<[f32; 2]>>>,
}

/// The zone's cues, clear of its walks, its lamps (`lamps`), its rocks and its water. A walk a site names that the
/// document doesn't have places none.
pub fn scale_cues(nature: &BenchNature, lamps: &[WalkLamp]) -> Cues {
    let spots = lamp_spots(lamps);
    let clear = |at: [f32; 2], reach: f32| {
        nature.walks.iter().all(|walk| from_polyline(at, &walk.points) >= reach + CUE_CLEAR)
            && spots.iter().all(|&spot| distance(at, spot) >= reach + LAMP_CLEAR)
            && from_rocks(at) >= reach + ROCK_CLEAR
            && Land::DIRECT.water_reach(at) > reach + WATER_CLEAR
            && !on_the_clearing(at)
    };
    let ruins = RUINS.iter().filter_map(|site| ruin_spot(site, nature, &clear)).collect();
    let fences = FENCES
        .iter()
        .map(|run| {
            let Some((a, b)) = leg(nature, run.walk, run.leg) else { return Vec::new() };
            let (way, left) = frame(a, b);
            let length = distance(a, b);
            let [from, to] = run.along.map(|share| share * length);
            let count = ((to - from) / FENCE_SPAN).floor() as u32;
            (0..=count)
                .map(|post| {
                    let along = from + post as f32 * FENCE_SPAN;
                    let out = run.side * run.out;
                    let at = [a[0] + way[0] * along + left[0] * out, a[1] + way[1] * along + left[1] * out];
                    clear(at, 0.1).then_some(at)
                })
                .collect()
        })
        .collect();
    Cues { ruins, fences }
}

impl Cues {
    /// How far `at` is from the nearest cue, across the ground, in metres: a ruin's from its reach, a fence's from
    /// its posts and the rails between them.
    pub fn from(&self, at: [f32; 2]) -> f32 {
        let ruins = self.ruins.iter().map(|ruin| distance(at, [ruin.at[0], ruin.at[2]]) - ruin.reach);
        let rails = self.fences.iter().flat_map(|posts| {
            posts.windows(2).filter_map(move |pair| match pair {
                [Some(a), Some(b)] => Some(from_polyline(at, &[*a, *b])),
                [Some(a), None] | [None, Some(a)] => Some(distance(at, *a)),
                _ => None,
            })
        });
        ruins.chain(rails).fold(f32::MAX, f32::min)
    }

    /// The cues' placements: each ruin at its foot, turned [`RUIN_FACING`] off its walk; each fence post on the
    /// ground, and a rail between each two that stand, pitched from the first's ground to the next's.
    pub fn placements(&self, land: &Land, placed: &dyn Fn(&str, [f32; 3]) -> Placement) -> Vec<Placement> {
        let mut placements: Vec<Placement> = (self.ruins.iter())
            .map(|ruin| Placement { turn: ruin.turn, ..placed(ruin.prefab, ruin.at) })
            .collect();
        for posts in &self.fences {
            let at = |[x, z]: [f32; 2]| [x, land.height([x, z]), z];
            placements.extend(posts.iter().flatten().map(|&post| placed(FENCE_POST_PREFAB, at(post))));
            for pair in posts.windows(2) {
                let [Some(a), Some(b)] = *pair else { continue };
                let (a, b) = (at(a), at(b));
                let across = distance([a[0], a[2]], [b[0], b[2]]);
                let rise = b[1] - a[1];
                // The rails run along the prefab's +X: a roll about Z lifts them to the next post, the yaw turns +X
                // to (cos, −sin) in (x, z), toward it.
                let yaw = det::atan2(-(b[2] - a[2]), b[0] - a[0]).to_degrees();
                let roll = det::atan2(rise, across).to_degrees();
                placements.push(Placement {
                    rotation: Some([0.0, yaw, roll]),
                    scale: [(across * across + rise * rise).sqrt(), 1.0, 1.0],
                    ..placed(FENCE_RAILS_PREFAB, a)
                });
            }
        }
        placements
    }
}

/// Each walk lamp's light and post, across the ground.
fn lamp_spots(lamps: &[WalkLamp]) -> Vec<[f32; 2]> {
    lamps
        .iter()
        .flat_map(|lamp| {
            let [x, _, z] = lamp.light.position;
            let (sin, cos) = det::sin_cos(lamp.turn.to_radians());
            // The turn takes +X to (cos, −sin) in (x, z): the post stands that way from the light.
            [[x, z], [x + cos * LAMP_POST_OUT, z - sin * LAMP_POST_OUT]]
        })
        .collect()
}

/// The walk `walk`'s leg `leg`'s ends, if it has one.
fn leg(nature: &BenchNature, walk: &str, leg: usize) -> Option<([f32; 2], [f32; 2])> {
    let points = &nature.walks.iter().find(|candidate| candidate.name == walk)?.points;
    Some((*points.get(leg)?, *points.get(leg + 1)?))
}

/// The way from `a` to `b` and its left seen from above, as [`super::rail_at`] has it.
fn frame(a: [f32; 2], b: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let length = distance(a, b).max(f32::EPSILON);
    let way = [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
    (way, [way[1], -way[0]])
}

/// Where a ruin stands beside its leg: of the spots a third to two thirds down it, either side and at three distances
/// out, those `clear` of everything by the ruin's reach, the one whose ground under it varies least, the first such
/// in that order; none if no spot is clear.
fn ruin_spot(site: &RuinSite, nature: &BenchNature, clear: &dyn Fn([f32; 2], f32) -> bool) -> Option<Ruin> {
    let (a, b) = leg(nature, site.walk, site.leg)?;
    let (way, left) = frame(a, b);
    let length = distance(a, b);
    let half = [site.size[0] / 2.0, site.size[1] / 2.0];
    let reach = (half[0] * half[0] + half[1] * half[1]).sqrt();
    let (sin, cos) = det::sin_cos(RUIN_FACING.to_radians());
    let mut best: Option<Ruin> = None;
    for step in 0..=6 {
        let along = length * (1.0 / 3.0 + step as f32 / 18.0);
        for side in [1.0, -1.0] {
            // Its length's way, the leg's turned so the end nearer the approach stands farther from the walk, and
            // its depth's, square to that.
            let long = [way[0] * cos - left[0] * side * sin, way[1] * cos - left[1] * side * sin];
            let across = [long[1], -long[0]];
            let turn = det::atan2(-long[1], long[0]).to_degrees();
            for out in [reach + 3.0, reach + 6.0, reach + 9.0] {
                let middle = [
                    a[0] + way[0] * along + left[0] * side * out,
                    a[1] + way[1] * along + left[1] * side * out,
                ];
                if !clear(middle, reach) {
                    continue;
                }
                // The ground over its footprint, five samples along and three across.
                let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
                for i in 0..5 {
                    for j in 0..3 {
                        let (u, v) = (-half[0] + i as f32 * half[0] / 2.0, -half[1] + j as f32 * half[1]);
                        let at = [
                            middle[0] + long[0] * u + across[0] * v,
                            middle[1] + long[1] * u + across[1] * v,
                        ];
                        let height = Land::DIRECT.height(at);
                        (low, high) = (low.min(height), high.max(height));
                    }
                }
                if best.as_ref().is_none_or(|best| high - low < best.ground[0] - best.ground[1]) {
                    best = Some(Ruin {
                        prefab: site.prefab,
                        at: [middle[0], low - RUIN_SINK, middle[1]],
                        turn,
                        reach,
                        ground: [high, low],
                    });
                }
            }
        }
    }
    best
}

/// The cues' assemblies and the fences' wood, beside `sources`; `stone` is the rock ground's material, the ruins'.
pub fn cue_sources(sources: &mut Vec<Source>, stone: AssetId) {
    let wood =
        EnvironmentMaterial { base_color: WOOD_BASE, roughness: 0.85, ..EnvironmentMaterial::default() };
    sources.push(Source::asset(
        WOOD_MATERIAL,
        document_bytes(&wood),
        ImportSettings::Material(MaterialSettings::default()),
    ));
    let wood = asset_id(PART, WOOD_MATERIAL);
    for (path, what, pieces) in [
        (FENCE_POST_PREFAB, "A fence's post", &fence_post_pieces()[..]),
        (FENCE_RAILS_PREFAB, "A fence's two rails, a metre long", &fence_rail_pieces()),
    ] {
        sources.push(Source::uncooked(
            path,
            boxes_assembly(what, pieces),
            ImportSettings::Assembly(MeshSettings {
                materials: BTreeMap::from([("wood".to_owned(), wood)]),
                ..MeshSettings::default()
            }),
        ));
    }
    for (path, bytes) in [(RUIN_WALL_PREFAB, ruin_wall()), (RUIN_ARCH_PREFAB, ruin_arch())] {
        sources.push(Source::uncooked(
            path,
            bytes,
            ImportSettings::Assembly(MeshSettings {
                materials: BTreeMap::from([("stone".to_owned(), stone)]),
                ..MeshSettings::default()
            }),
        ));
    }
}

/// The fences' wood, linear: a grey, sun-bleached brown, darker than the meadow's turf, so a fence reads as a line
/// across it.
const WOOD_BASE: [f32; 4] = [0.2, 0.15, 0.1, 1.0];

/// A fence's post: 12 cm square, 1.1 m over the ground and 0.3 m into it, about its foot at the origin.
fn fence_post_pieces() -> [Piece; 1] {
    [([0.12, 1.4, 0.12], [0.0, 0.4, 0.0], "wood")]
}

/// A fence's two rails, from its post at the origin a metre along +X (the next post's middle), which each placement
/// stretches to the span: 8 cm tall and 5 cm thick, at knee and hip height, each inside both posts at its ends.
fn fence_rail_pieces() -> [Piece; 2] {
    [([1.0, 0.08, 0.05], [0.5, 0.45, 0.0], "wood"), ([1.0, 0.08, 0.05], [0.5, 0.9, 0.0], "wood")]
}

/// The broken wall's assembly: a length of `#wall` 5 m long and 2.6 m tall with a moon window, a gap, then the next
/// length's stump, 1.2 m, and three blocks of rubble on the ground, along +X about the origin, in the one `stone` slot.
fn ruin_wall() -> Vec<u8> {
    ruin(
        "The nature zone's broken wall",
        &[
            "(shape: Some(Wall((size: (5.0, 2.6, 0.42), openings: [(kind: Moon, at: (0.5, 0.9), size: (1.1, \
             1.1))]))), at: (-1.6, 0.0, 0.0), slot: Some(\"stone\"))",
            "(shape: Some(Wall((size: (2.2, 1.2, 0.42)))), at: (2.4, 0.0, 0.0), slot: Some(\"stone\"))",
            "(piece: \"#box\", scale: (0.62, 0.38, 0.5), at: (1.05, 0.14, 0.78), turn: 25.0, slot: Some(\"stone\"))",
            "(piece: \"#box\", scale: (0.5, 0.32, 0.44), at: (2.3, 0.11, -0.92), turn: -40.0, slot: \
             Some(\"stone\"))",
            "(piece: \"#box\", scale: (0.8, 0.3, 0.55), at: (-0.4, 0.1, 1.02), turn: 60.0, slot: Some(\"stone\"))",
        ],
    )
}

/// The fallen arch's assembly: a length of `#wall` 3.6 m long and 3.2 m tall holding a moon gate, a `#column` beside
/// it at full height and the stump of its pair, the lintel that spanned them and the pair's shaft lying on the ground
/// beside them, along +X about the origin, in the one `stone` slot.
fn ruin_arch() -> Vec<u8> {
    ruin(
        "The nature zone's fallen arch",
        &[
            "(shape: Some(Wall((size: (3.6, 3.2, 0.5), openings: [(kind: Gate, size: (2.2, 2.0))]))), at: (-1.6, \
             0.0, 0.0), slot: Some(\"stone\"))",
            "(shape: Some(Column((height: 3.2, radius: 0.18, base: (0.3, 0.26), cap: (0.42, 0.22)))), at: (1.2, 0.0, \
             0.0), slot: Some(\"stone\"))",
            "(shape: Some(Column((height: 1.1, radius: 0.18, base: (0.3, 0.26), cap: (0.42, 0.0)))), at: (3.4, 0.0, \
             0.0), slot: Some(\"stone\"))",
            "(piece: \"#box\", scale: (3.0, 0.3, 0.34), at: (2.1, 0.12, 1.2), turn: 14.0, slot: Some(\"stone\"))",
            "(piece: \"#box\", scale: (1.9, 0.32, 0.32), at: (2.7, 0.13, -1.1), turn: -28.0, slot: Some(\"stone\"))",
        ],
    )
}

/// An assembly of `place`'s entries in one `stone` slot, its maps two metres a repeat, with `what` its comment.
fn ruin(what: &str, place: &[&str]) -> Vec<u8> {
    format!(
        "// {what}, generated by the benchmark's nature zone (`sapphire_pipeline::bench::nature`).
(
    type: \"sapphire::pipeline::Assembly\",
    version: 1,
    data: (
        kits: {{}},
        slots: [(name: \"stone\", tile: (2.0, 2.0), projection: Box)],
        surfaces: [],
        place: [
            {},
        ],
    ),
)
",
        place.join(",\n            ")
    )
    .into_bytes()
}
