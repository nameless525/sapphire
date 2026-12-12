//! A tree's levels and its canopy proxy (M6 G3), built by the foliage bake once its normals and
//! wind data are in: [`FoliageSettings::levels`] and [`FoliageSettings::proxy`].
//!
//! - **Cards thinned and grown:** a level keeps its share of LOD0's cards clump by clump, so the
//!   crown thins evenly rather than losing a side, in a fixed hashed order, so a coarser level's
//!   cards are among the finer one's. Each kept card is drawn as a copy grown by
//!   `1 / sqrt(share)` about its center: the crown keeps its coverage and its silhouette as it
//!   thins, its leaves larger. A copy keeps its card's normal, texture coordinates and wind data,
//!   so a level shades and moves as LOD0 does. Thinning needs several small cards a clump: a clump
//!   of fewer than [`MIN_CLUMP_CARDS`] pieces, or with one over [`MAX_CARD_SHARE`] of its radius (a
//!   one-piece blob canopy, or quads welded together), is refused ([`FoliageError::CoarseCards`])
//!   rather than kept whole and drawn ever larger.
//! - **Wood simplified:** the trunk's and branches' triangles by meshoptimizer's simplifier, each
//!   level from the one before, toward its share of LOD0's, within [`WOOD_ERROR`] of the
//!   mesh's extent: rings and twigs go first.
//! - **A level's error** is the farthest a grown card's corner moved, or the wood strayed (its
//!   simplifications' errors summed, level after level), in
//!   meters, never below the level before's: what an entity's choice of level and a cascade's read.
//!   The foliage field chooses by distance (its tier's `level_distances`).
//! - **The proxy:** per clump of cards, a closed hull: a geodesic sphere (an icosahedron split once,
//!   42 vertices and 80 triangles) stretched to the ellipsoid of its cards' spread, each semi-axis
//!   `√5 ×` their RMS offset along it (a solid ellipsoid's) times [`PROXY_FILL`], since light
//!   passes between a clump's cards. Opaque in the leaves' material slot, it carries the wind as
//!   the cards do, but no flutter, and the clump's phase. A hanging mesh's hull hangs from its clump's
//!   top as the cards hang from theirs (M6 G10), so its shadow swings with them.
//!
//! Every step is integer hashing, sorting and `+ − × ÷ sqrt` on positions, and meshoptimizer, so
//! the bake repeats byte for byte.

use glam::Vec3;
use meshopt::{SimplifyOptions, VertexDataAdapter};
use sapphire_assets::mesh::{FoliageVertex, Lod, Submesh};

use super::{Clumps, FoliageError, FoliageSettings, Stance, pieces};
use crate::mesh::ImportedMesh;

/// How far the wood's simplifier may stray at any level, as a share of the mesh's extent: 5 cm on
/// a 10 m tree.
pub const WOOD_ERROR: f32 = 0.005;

/// The fewest cards a clump thins from (levels).
pub const MIN_CLUMP_CARDS: usize = 4;

/// The largest a card's radius may be as a share of its clump's, for levels: the generated conifer's sprays
/// reach 0.54, the broadleaves' and the sample's cards about 0.37.
pub const MAX_CARD_SHARE: f32 = 0.75;

/// A proxy's semi-axes as a share of the solid ellipsoid its clump's spread gives: light passes
/// between the cards, so the hull is drawn a little inside them.
pub const PROXY_FILL: f32 = 0.8;

/// The proxy's semi-axes are never below this share of their longest.
const PROXY_FLATTEST: f32 = 0.2;

/// A card's place in the hashed order its clump keeps cards in.
fn rank(card: usize) -> u64 {
    // SplitMix64's finalizer.
    let mut z = (card as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// One of LOD0's submeshes, split into its cards' triangles (with each one's card) and its wood's.
struct Split {
    material: u32,
    cards: Vec<(usize, [u32; 3])>,
    wood: Vec<u32>,
}

/// Builds the levels and the proxy `settings` ask for into `mesh` (LOD0 alone, baked, its
/// foliage stream written): copies of the kept cards' vertices appended, each level's submeshes
/// after LOD0's indices, and the proxy's after theirs ([`ImportedMesh::proxy`]). `transferred`
/// marks the cards' vertices, `clumps` (with clump normals) their clumps, `welded` the bake's weld
/// groups and `stance` its wind weights' frame.
pub(super) fn build(
    mesh: &mut ImportedMesh,
    settings: &FoliageSettings,
    transferred: &[bool],
    clumps: Option<&Clumps>,
    welded: &(Vec<usize>, usize),
    stance: Stance,
) -> Result<(), FoliageError> {
    if mesh.skin.is_some() || !mesh.morph_targets.is_empty() {
        return Err(FoliageError::NotStatic);
    }
    let (card_of_vertex, cards) = pieces(mesh, transferred, welded);
    if cards == 0 {
        return Err(FoliageError::NoCards);
    }
    let positions: Vec<Vec3> = mesh.vertices.iter().map(|v| Vec3::from(v.position)).collect();
    // Each card's center, and its clump: its first vertex's (one clump for every card without clumps).
    let mut sums = vec![(Vec3::ZERO, 0.0f32); cards];
    let mut clump_of_card = vec![0usize; cards];
    for (index, &card) in card_of_vertex.iter().enumerate().rev() {
        if card != usize::MAX {
            sums[card].0 += positions[index];
            sums[card].1 += 1.0;
            clump_of_card[card] = clumps.map_or(0, |clumps| clumps.of_vertex[index]);
        }
    }
    let centers: Vec<Vec3> = sums.iter().map(|&(sum, n)| sum / n.max(1.0)).collect();
    let splits: Vec<Split> = mesh.lods[0]
        .submeshes
        .iter()
        .map(|submesh| {
            let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
            let mut split = Split { material: submesh.material, cards: Vec::new(), wood: Vec::new() };
            for triangle in mesh.indices[range].as_chunks::<3>().0 {
                let card = triangle.map(|i| card_of_vertex[i as usize]);
                if card[0] != usize::MAX && card.iter().all(|&c| c == card[0]) {
                    split.cards.push((card[0], *triangle));
                } else {
                    split.wood.extend_from_slice(triangle);
                }
            }
            split
        })
        .collect();

    if !settings.levels.is_empty() {
        let raw: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| v.position).collect();
        let adapter = VertexDataAdapter::new(bytemuck::cast_slice(&raw), size_of::<[f32; 3]>(), 0)
            .expect("tightly packed positions");
        let scale = meshopt::simplify_scale(&adapter);
        // Each clump's cards in the order they're kept.
        let clump_count = clump_of_card.iter().copied().max().map_or(0, |max| max + 1);
        let mut order: Vec<Vec<usize>> = vec![Vec::new(); clump_count];
        for card in 0..cards {
            order[clump_of_card[card]].push(card);
        }
        for clump in &mut order {
            clump.sort_by_key(|&card| (rank(card), card));
        }
        coarse_cards(&card_of_vertex, &positions, &centers, &order)?;
        let mut wood: Vec<Vec<u32>> = splits.iter().map(|split| split.wood.clone()).collect();
        // The cards' error is the farthest a grown corner moved; a submesh's wood's, each simplification's
        // added to the ones before, as the optimizer bounds a chain of steps.
        let mut error = 0.0f32;
        let mut wood_errors = vec![0.0f32; splits.len()];
        let mut copy = vec![u32::MAX; positions.len()];
        let mut built = Vec::with_capacity(settings.levels.len());
        for level in &settings.levels {
            let mut kept = vec![false; cards];
            for clump in &order {
                let keep = ((clump.len() as f32 * level.cards).ceil() as usize).clamp(1, clump.len());
                for &card in &clump[..keep] {
                    kept[card] = true;
                }
            }
            let grow = 1.0 / level.cards.sqrt();
            copy.fill(u32::MAX);
            let mut submeshes = Vec::with_capacity(splits.len());
            for ((split, wood), wood_error) in splits.iter().zip(&mut wood).zip(&mut wood_errors) {
                let lod0_wood = split.wood.len();
                let target = (lod0_wood as f32 * level.wood) as usize / 3 * 3;
                if wood.len() > target {
                    let mut strayed = 0.0;
                    *wood = meshopt::simplify(
                        wood,
                        &adapter,
                        target,
                        WOOD_ERROR,
                        SimplifyOptions::None,
                        Some(&mut strayed),
                    );
                    *wood_error += strayed * scale;
                    error = error.max(*wood_error);
                }
                let first_index = mesh.indices.len() as u32;
                mesh.indices.extend_from_slice(wood);
                for &(card, triangle) in split.cards.iter().filter(|(card, _)| kept[*card]) {
                    for index in triangle {
                        let at = &mut copy[index as usize];
                        if *at == u32::MAX {
                            let center = centers[card];
                            let mut vertex = mesh.vertices[index as usize];
                            let p = positions[index as usize];
                            let grown = center + (p - center) * grow;
                            error = error.max(grown.distance(p));
                            vertex.position = grown.to_array();
                            *at = mesh.vertices.len() as u32;
                            mesh.vertices.push(vertex);
                            mesh.authored_outline.push(mesh.authored_outline[index as usize]);
                            mesh.foliage.push(mesh.foliage[index as usize]);
                        }
                        mesh.indices.push(*at);
                    }
                }
                let index_count = mesh.indices.len() as u32 - first_index;
                if index_count > 0 {
                    submeshes.push(Submesh { first_index, index_count, material: split.material });
                }
            }
            built.push(Lod { vertex_count: mesh.vertices.len() as u32, error, submeshes });
        }
        mesh.lods.extend(built);
    }

    if settings.proxy {
        let clumps = clumps.expect("the settings' check holds a proxy to clump normals");
        let material = splits
            .iter()
            .find(|split| !split.cards.is_empty())
            .map(|split| split.material)
            .expect("a mesh with cards has a submesh of them");
        proxy(mesh, clumps, &positions, material, stance);
    }
    Ok(())
}

/// Refuses levels for cards that thinning can't keep the crown's shape with: a clump of fewer than
/// [`MIN_CLUMP_CARDS`] pieces, or one whose largest piece's radius is over [`MAX_CARD_SHARE`] of the clump's
/// (its cards' farthest vertex from their mean center). A kit's blob canopy, or crossed quads welded into one
/// piece, would otherwise be kept whole at every level and drawn ever larger (2.8 times at an eighth of the
/// cards). `order` lists each clump's cards.
fn coarse_cards(
    card_of_vertex: &[usize],
    positions: &[Vec3],
    centers: &[Vec3],
    order: &[Vec<usize>],
) -> Result<(), FoliageError> {
    let mut piece_radius = vec![0.0f32; centers.len()];
    for (index, &card) in card_of_vertex.iter().enumerate() {
        if card != usize::MAX {
            piece_radius[card] = piece_radius[card].max(positions[index].distance(centers[card]));
        }
    }
    for (clump, cards) in order.iter().enumerate().filter(|(_, cards)| !cards.is_empty()) {
        let center = cards.iter().map(|&card| centers[card]).sum::<Vec3>() / cards.len() as f32;
        let radius = cards
            .iter()
            .map(|&card| centers[card].distance(center) + piece_radius[card])
            .fold(0.0f32, f32::max);
        let piece = cards.iter().map(|&card| piece_radius[card]).fold(0.0f32, f32::max);
        if cards.len() < MIN_CLUMP_CARDS || piece > MAX_CARD_SHARE * radius {
            return Err(FoliageError::CoarseCards { clump, cards: cards.len(), piece, radius });
        }
    }
    Ok(())
}

/// Appends the canopy proxy over `clumps` (of the vertices at LOD0's `positions`) to `mesh`, in
/// `material` (see the [module docs](self)).
fn proxy(mesh: &mut ImportedMesh, clumps: &Clumps, positions: &[Vec3], material: u32, stance: Stance) {
    let (sphere, triangles) = geodesic();
    let count = clumps.clumps.len();
    // Per clump: its vertices' sum, squared offsets' sum (after the center is known), count and first; and
    // its top, which a hanging clump's hull hangs from.
    let mut sums = vec![(Vec3::ZERO, 0.0f32, usize::MAX); count];
    let mut tops = vec![f32::NEG_INFINITY; count];
    for (index, &clump) in clumps.of_vertex.iter().enumerate() {
        if clump != usize::MAX {
            let sum = &mut sums[clump];
            sum.0 += positions[index];
            sum.1 += 1.0;
            sum.2 = sum.2.min(index);
            tops[clump] = tops[clump].max(positions[index].y);
        }
    }
    let centers: Vec<Vec3> = sums.iter().map(|&(sum, n, _)| sum / n.max(1.0)).collect();
    let mut spread = vec![Vec3::ZERO; count];
    for (index, &clump) in clumps.of_vertex.iter().enumerate() {
        if clump != usize::MAX {
            let offset = positions[index] - centers[clump];
            spread[clump] += offset * offset;
        }
    }
    let first_index = mesh.indices.len() as u32;
    for clump in 0..count {
        let (_, n, first) = sums[clump];
        if first == usize::MAX {
            continue;
        }
        let rms = (spread[clump] / n).map(f32::sqrt);
        let radii = rms * (5.0f32.sqrt() * PROXY_FILL);
        let radii = radii.max(Vec3::splat((radii.max_element() * PROXY_FLATTEST).max(1e-3)));
        let template = mesh.vertices[first];
        let phase = mesh.foliage[first].phase;
        let base = mesh.vertices.len() as u32;
        for &direction in &sphere {
            let p = centers[clump] + direction * radii;
            let normal = (direction / radii).normalize();
            let mut vertex = template;
            vertex.position = p.to_array();
            vertex.normal = normal.to_array();
            vertex.outline_normal = normal.to_array();
            mesh.vertices.push(vertex);
            mesh.authored_outline.push(false);
            let (sway, bend) = stance.wind(p, Some(tops[clump]));
            mesh.foliage.push(FoliageVertex {
                sway,
                bend,
                flutter: 0.0,
                phase,
                gradient: 1.0,
                hang: stance.hang(p, Some(tops[clump])),
            });
        }
        mesh.indices.extend(triangles.iter().flatten().map(|&index| base + index));
    }
    let index_count = mesh.indices.len() as u32 - first_index;
    mesh.proxy = (index_count > 0).then_some(Submesh { first_index, index_count, material });
}

/// A unit geodesic sphere: an icosahedron with each edge split at its midpoint, pushed out to the
/// sphere. Its 42 points and 80 triangles, wound outward.
fn geodesic() -> (Vec<Vec3>, Vec<[u32; 3]>) {
    // The golden ratio's icosahedron, normalized.
    let t = (1.0 + 5.0f32.sqrt()) / 2.0;
    let mut points: Vec<Vec3> = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ]
    .into_iter()
    .map(|p| Vec3::from(p).normalize())
    .collect();
    let faces: [[u32; 3]; 20] = [
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    let mut midpoints = std::collections::BTreeMap::new();
    let mut midpoint = |a: u32, b: u32, points: &mut Vec<Vec3>| -> u32 {
        *midpoints.entry((a.min(b), a.max(b))).or_insert_with(|| {
            points.push(((points[a as usize] + points[b as usize]) * 0.5).normalize());
            points.len() as u32 - 1
        })
    };
    let mut triangles = Vec::with_capacity(faces.len() * 4);
    for [a, b, c] in faces {
        let (ab, bc, ca) =
            (midpoint(a, b, &mut points), midpoint(b, c, &mut points), midpoint(c, a, &mut points));
        triangles.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
    }
    (points, triangles)
}

#[cfg(test)]
mod tests;
