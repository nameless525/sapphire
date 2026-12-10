//! Zones in the simulation (M3 W4): what a transition does to the fixed step.
//!
//! A zone is simulation data as well as cells: its colliders, its terrain's field ([`zone_statics`], M6
//! W12b) and its frozen water's ice ([`ice_colliders`], M6 V6b), its navmesh and the spawners it arrives at.
//! [`ZoneGround`] is those, built from a zone's cooked bytes between steps. A simulation holds what it might
//! enter on its shelf ([`Simulation::add_zone`](crate::Simulation::add_zone)), and
//! [`Simulation::enter_zone`](crate::Simulation::enter_zone) swaps one in, between two steps:
//!
//! 1. Everyone but the traveller and its party goes. Their IDs are never used again.
//! 2. The collision world takes the new zone's statics, keeping its bodies, and the navmesh is the new
//!    zone's, with no paths on it. So are its triggers, encounters and checkpoints, which the shelf built as
//!    it took the zone and which keep what they'd done when it was left (M3 G1).
//! 3. The travellers stand at the spawner, as [`Simulation::teleport`](crate::Simulation::teleport) stands one.
//!
//! **It's a pure function of cooked bytes at a tick boundary,** which is why it stays deterministic however
//! long the load took: no step runs while a wipe covers a load, so nothing the frame does reaches the fixed
//! step, and the tick, the clocks and the random stream come through untouched. A replay records the entry,
//! at the tick it came before ([`ReplayCommand::EnterZone`](crate::replay::ReplayCommand::EnterZone)), by the
//! shelf's row and the zone's spawner.
//!
//! **What pins it:** every row's digest goes in [`Simulation::tables_hash`](crate::Simulation::tables_hash),
//! so a replay refuses to start on zones that aren't the ones it recorded, and from the first entry the
//! current zone's goes in [`Simulation::checksum`](crate::Simulation::checksum), so the first tick a run
//! differs at says so if it's in another. A simulation with an empty shelf hashes what it always did, so no
//! recorded replay moved for any of this.
//!
//! Nothing here runs in a step, so the shelf and a swap may allocate, but for [`TerrainHeights::height_at`],
//! which a navmesh's ground polygons read in the step (M6 W12c) and which allocates nothing: a binary search
//! of the cells and four decodes.

use std::sync::Arc;

use sapphire_colliders::document::MIN_TRIANGLE_AREA;
use sapphire_colliders::{ArchivedColliderSet, ColliderError};
use sapphire_ecs::prelude::*;
use sapphire_math::Vec3;
use sapphire_navmesh::NavMeshError;
use sapphire_physics::{
    ColliderId, ColliderSet, Group, HeightField, PhysicsWorld, Pose, StaticCollider, StaticGeometryView,
    StaticShape, WorldError,
};
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;
use sapphire_zone::terrain::ArchivedCookedTerrainField;
use sapphire_zone::water::{ArchivedCookedWaterVolume, ArchivedWaterShape, RiverPoint, WaterSurface};
use sapphire_zone::{Zone, ZoneError};

use crate::actions::Controls;
use crate::actors::{ActorId, ActorTable, Teleports};
use crate::brain::Brain;
use crate::checksum::StateHasher;
use crate::controller::{CharacterController, CharacterWorld, ControllerDrive, ControllerState, actor_body};
use crate::encounter::{SimZone, ZoneCast, ZoneStartError};
use crate::hits::HitQuery;
use crate::intents::IntentRing;
use crate::movement::ActorTransform;
use crate::moves::{MoveLibrary, MoveOutput, MoveRunner, WarpTarget};
use crate::navigation::{SimNavigation, WalkPath};
use crate::party::Party;
use crate::resolve::Fighter;
use crate::timeline::TimelineRun;

/// The static colliders a zone stands on: its collider set's, each by its place in the set, then its terrain's
/// ([`terrain_colliders`]), with IDs after the set's, then its frozen water's ice ([`ice_colliders`], M6 V6b), with
/// IDs after those, from its cooked `water` (its simulation half's, in its order). A zone with no terrain and no
/// ice is its set's alone, exactly as [`PhysicsWorld::from_cooked`] builds it, so its statics' digest and every
/// replay on it stay as they were; so does a zone with terrain and no ice, as W12b built it.
pub fn zone_statics(
    set: Option<&ArchivedColliderSet>,
    terrain: Option<&ArchivedCookedTerrainField>,
    water: &[ArchivedCookedWaterVolume],
) -> Result<Vec<StaticCollider>, WorldError> {
    let mut statics = match set {
        Some(set) => StaticCollider::from_cooked(set)?,
        None => Vec::new(),
    };
    if let Some(field) = terrain {
        let first = ColliderId(statics.len() as u32);
        statics.extend(terrain_colliders(field, first));
    }
    let first = ColliderId(statics.len() as u32);
    statics.extend(ice_colliders(water, first));
    Ok(statics)
}

/// Whether any of a zone's `water` freezes into ice the collision world stands ([`ice_colliders`]): a frozen lake
/// or river. A zone with no collider set, no terrain and no ice has no statics of its own.
#[must_use]
pub fn has_ice(water: &[ArchivedCookedWaterVolume]) -> bool {
    water.iter().any(is_ice)
}

/// Whether a body's surface is ice the collision world stands ([`ice_colliders`]): a lake's or a river's, frozen.
/// The sea never freezes, as it never draws as ice (M6 V6).
#[must_use]
pub fn is_ice(body: &ArchivedCookedWaterVolume) -> bool {
    body.surface() == WaterSurface::Frozen && !matches!(body.shape, ArchivedWaterShape::Ocean { .. })
}

/// A zone's frozen water in the collision world (M6 V6b): each frozen lake's and river's surface a two-sided
/// [`StaticShape::Mesh`] at the ice's height, in the zone's water order, with IDs from `first`, in
/// [`Group::World`] and tagged [`Group::Ice`]. A character stands, walks and lands on it as on any ground, and a
/// camera or a blow meets it; only the water query's floor ray passes it, to the bed
/// ([`PhysicsWorld::floor_below`]), so the query reports the water under the ice as it did before the ice stood
/// (frozen: a swim starts in none, but a diver from open water swims on under it). A lake's is its outline at its
/// height ([`outline_triangles`]); a river's the shape of its water's column, its stretches, bends and round ends
/// (`river_ice`). Each triangle faces up (counter-clockwise seen from above), so a ragdoll, which a mesh pushes out
/// its front only, lands on it too.
/// The ice is a sheet with no thickness at the surface's height. A liquid body and the sea make none, so a zone
/// without ice keeps its statics and its digest. Built at load: nothing here runs in a step.
pub fn ice_colliders(
    water: &[ArchivedCookedWaterVolume],
    first: ColliderId,
) -> impl Iterator<Item = StaticCollider> + '_ {
    water
        .iter()
        .filter(|body| is_ice(body))
        .map(|body| {
            let (vertices, indices) = match &body.shape {
                ArchivedWaterShape::Lake { outline, height } => {
                    let outline: Vec<[f32; 2]> =
                        outline.iter().map(|point| point.each_ref().map(|value| value.to_native())).collect();
                    let height = height.to_native();
                    let vertices = outline.iter().map(|&[x, z]| Vec3::new(x, height, z)).collect();
                    (vertices, outline_triangles(&outline))
                }
                ArchivedWaterShape::River { points } => {
                    river_ice(&points.iter().map(|point| point.to_native()).collect::<Vec<_>>())
                }
                // Never: the sea doesn't freeze (`is_ice`).
                ArchivedWaterShape::Ocean { .. } => (Vec::new(), Vec::new()),
            };
            // Every frozen body stands one collider, so its place among them is its place among the frozen bodies.
            // A lake's outline encloses area and a river's stretches have length and width, so none is empty.
            StaticShape::Mesh { vertices, indices }
        })
        .zip(first.0..)
        .map(|(shape, id)| StaticCollider {
            id: ColliderId(id),
            shape,
            pose: Pose::IDENTITY,
            memberships: Group::World | Group::Ice,
        })
}

/// The triangles of the simple polygon `outline`, `(x, z)` points in either winding, as indices into it, by
/// clipping ears: each faces up (counter-clockwise seen from above, +Y), none lies outside the outline, and
/// together they cover it. A corner on a straight line between its neighbours goes with no triangle, as does a
/// sliver thinner than the physics world takes ([`MIN_TRIANGLE_AREA`], twice its area), so every triangle
/// builds. Plain `f32` arithmetic over the points in their order, so every machine clips the same ears. Should
/// rounding leave no ear a full turn round, the next convex corner goes regardless, and after a second turn any
/// corner, so it always ends.
#[must_use]
pub fn outline_triangles(outline: &[[f32; 2]]) -> Vec<[u32; 3]> {
    let point = |index: u32| outline[index as usize];
    // Twice the area of the triangle `a`, `b`, `c` across the ground, positive where it faces up: its normal's Y.
    let turn = |a: u32, b: u32, c: u32| {
        let ([ax, az], [bx, bz], [cx, cz]) = (point(a), point(b), point(c));
        (bz - az) * (cx - ax) - (bx - ax) * (cz - az)
    };
    let mut ring: Vec<u32> = (0..outline.len() as u32).collect();
    // Wound the way an upward triangle turns, so every ear is a positive turn.
    let twice_area: f32 = (1..ring.len().saturating_sub(1)).map(|i| turn(0, ring[i], ring[i + 1])).sum();
    if twice_area < 0.0 {
        ring.reverse();
    }
    let mut triangles = Vec::with_capacity(outline.len().saturating_sub(2));
    let (mut at, mut misses) = (0, 0);
    while ring.len() >= 3 {
        let count = ring.len();
        at %= count;
        let (a, b, c) = (ring[(at + count - 1) % count], ring[at], ring[(at + 1) % count]);
        let area = turn(a, b, c);
        // No other corner in the triangle or on its edges, or the cut along `c`→`a` would leave the outline.
        let holds = |q: u32| {
            q != a && q != b && q != c && turn(a, b, q) >= 0.0 && turn(b, c, q) >= 0.0 && turn(c, a, q) >= 0.0
        };
        // A full turn round with no ear takes the next convex corner, and a second turn round any corner.
        let stuck = misses >= count;
        let ear =
            misses >= 2 * count || area == 0.0 || (area > 0.0 && (stuck || !ring.iter().any(|&q| holds(q))));
        if !ear {
            at += 1;
            misses += 1;
            continue;
        }
        if area >= MIN_TRIANGLE_AREA {
            triangles.push([a, b, c]);
        }
        if count == 3 {
            break;
        }
        ring.remove(at);
        misses = 0;
    }
    triangles
}

/// How many times [`river_ice`] halves an arc of a quarter turn or less: 8 triangles to it, so a chord falls short
/// of the round edge by at most half a percent of the radius (2 cm at 4 m).
const ARC_HALVINGS: u32 = 3;

/// A river's ice (M6 V6b): the shape its water's column is ([`sapphire_zone`]'s `river_column`, a union of
/// round-ended stretches, each point's surface and width blended straight along them, a point held by more than one
/// taking the nearest's surface), as triangles each facing up:
///
/// - **Along each stretch** a flat polygon at the surface the stretch blends to, so its height is the column's: its
///   ends square to the stretch at its points' half widths, but on a bend's inner side, where the two stretches'
///   banks overlap, cut from the bend point to where their inner banks (each tapering as its stretch's width
///   does) cross, which is where the nearer stretch changes.
/// - **At each bend** a flat fan at the bend point's height over the wedge outside it, where the nearest point of
///   both stretches is the bend point.
/// - **At each end** a flat half-disc fan beyond the point, the column's round end.
///
/// The banks cross about `half · tan(turn / 2)` back along each stretch. A stretch's two cuts share its length, the
/// earlier bend's first, so each polygon stays convex; a bend too sharp for what its stretches have left (on a river
/// with stretches as long as it is wide, past about 90°), or turned straight back, keeps square inner ends,
/// overlapping. There a body stands on the higher stretch's ice: exact on a level river, and on a falling one above
/// the column's height by at most what the river falls from the point before the bend to the point after it.
fn river_ice(points: &[RiverPoint]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let unit = |[x, z]: [f32; 2]| {
        let length = (x * x + z * z).sqrt();
        [x / length, z / length]
    };
    // Each stretch across the ground, its direction unit length, and its length: at least `MIN_STRETCH`.
    let ground = |pair: &[RiverPoint]| [pair[1].at[0] - pair[0].at[0], pair[1].at[2] - pair[0].at[2]];
    let along: Vec<[f32; 2]> = points.windows(2).map(|pair| unit(ground(pair))).collect();
    let lengths: Vec<f32> = points.windows(2).map(ground).map(|[x, z]| (x * x + z * z).sqrt()).collect();
    let across = |[x, z]: [f32; 2]| [-z, x];
    let dot = |a: [f32; 2], b: [f32; 2]| a[0] * b[0] + a[1] * b[1];
    let cross = |a: [f32; 2], b: [f32; 2]| a[0] * b[1] - a[1] * b[0];
    // Each bend's inner side (1 where it turns toward the stretches' `across`, −1 the other way) and where the inner
    // banks cross there, if its stretches have room for it: in point order, the stretch before keeping what the
    // cut at its start took (`taken`, a share of it), so its two cuts never pass each other.
    let mut bends: Vec<Option<(f32, [f32; 2])>> = vec![None; points.len()];
    let mut taken = 0.0;
    for index in 1..points.len().saturating_sub(1) {
        let (a, b) = (along[index - 1], along[index]);
        let turn = dot(across(a), b);
        let inner = if turn > 0.0 { 1.0 } else { -1.0 };
        // A stretch's inner bank, through its points' half widths: where it is at `point`.
        let bank = |point: &RiverPoint, direction: [f32; 2]| {
            let half = point.width * 0.5 * inner;
            let side = across(direction);
            [point.at[0] + side[0] * half, point.at[2] + side[1] * half]
        };
        let (bend, before, after) = (&points[index], &points[index - 1], &points[index + 1]);
        let (near_a, near_b) = (bank(bend, a), bank(bend, b));
        let (far_a, far_b) = (bank(before, a), bank(after, b));
        let (to_a, to_b) =
            ([far_a[0] - near_a[0], far_a[1] - near_a[1]], [far_b[0] - near_b[0], far_b[1] - near_b[1]]);
        let between = [near_b[0] - near_a[0], near_b[1] - near_a[1]];
        // Where the banks cross, as shares of each stretch back and on from the bend: no number on a straight run,
        // where they never do. A turn straight back, or within a degree of it, has no cut.
        let denominator = cross(to_a, to_b);
        let (back, on) = (cross(between, to_b) / denominator, cross(between, to_a) / denominator);
        let fits = dot(a, b) > -1.0 + 1e-4 && back >= 0.0 && on >= 0.0 && back <= 1.0 - taken && on <= 1.0;
        bends[index] = fits.then_some((inner, [near_a[0] + to_a[0] * back, near_a[1] + to_a[1] * back]));
        taken = if fits { on } else { 0.0 };
    }
    let mut mesh = IceMesh::default();
    let mut outline: Vec<[f32; 2]> = Vec::new();
    for (stretch, &direction) in along.iter().enumerate() {
        let (from, to) = (&points[stretch], &points[stretch + 1]);
        let side = across(direction);
        // An end's corners, from the stretch's `across` side to the other: square, or cut on a bend's inner side.
        let end = |point: &RiverPoint, bend: Option<(f32, [f32; 2])>, outline: &mut Vec<[f32; 2]>| {
            let half = point.width * 0.5;
            let [x, _, z] = point.at;
            let square = |sign: f32| [x + side[0] * half * sign, z + side[1] * half * sign];
            match bend {
                Some((inner, crossing)) if inner > 0.0 => outline.extend([crossing, [x, z], square(-1.0)]),
                Some((_, crossing)) => outline.extend([square(1.0), [x, z], crossing]),
                None => outline.extend([square(1.0), square(-1.0)]),
            }
        };
        outline.clear();
        end(from, bends[stretch], &mut outline);
        let far = outline.len();
        end(to, bends[stretch + 1], &mut outline);
        outline[far..].reverse();
        // Each corner at the surface the stretch blends to there, by its place along it: one plane.
        let height = |[x, z]: [f32; 2]| {
            let t = dot([x - from.at[0], z - from.at[2]], direction) / lengths[stretch];
            Vec3::new(x, from.at[1] + (to.at[1] - from.at[1]) * t, z)
        };
        let first = height(outline[0]);
        for pair in outline[1..].windows(2) {
            mesh.triangle(first, height(pair[0]), height(pair[1]));
        }
    }
    let flip = |[x, z]: [f32; 2]| [-x, -z];
    let mut rim = Vec::new();
    for (index, point) in points.iter().enumerate() {
        rim.clear();
        let before = index.checked_sub(1).map(|stretch| along[stretch]);
        let after = along.get(index).copied();
        match (before, after) {
            // A bend: the wedge outside it, from the first stretch's side through the way it turns away to the
            // second's. The side away from the turn; turning straight back, either, the wedge a half-disc ahead.
            (Some(a), Some(b)) => {
                // Straight on, or near enough that no wedge is wider than a sliver, there's none.
                let away = [a[0] - b[0], a[1] - b[1]];
                if away[0] * away[0] + away[1] * away[1] < 1e-12 {
                    continue;
                }
                let sign = if across(a)[0] * b[0] + across(a)[1] * b[1] > 0.0 { -1.0 } else { 1.0 };
                let [first, last] = [across(a), across(b)].map(|side| side.map(|value| value * sign));
                arc(first, unit(away), &mut rim);
                arc(unit(away), last, &mut rim);
            }
            // An end: the half-disc beyond it, round from one side through the way out to the other.
            (None, Some(out)) | (Some(out), None) => {
                let out = if before.is_none() { flip(out) } else { out };
                arc(across(out), out, &mut rim);
                arc(out, flip(across(out)), &mut rim);
            }
            (None, None) => {}
        }
        let half = point.width * 0.5;
        let [x, y, z] = point.at;
        let middle = Vec3::new(x, y, z);
        for pair in rim.windows(2) {
            let [p, q] = [pair[0], pair[1]].map(|[dx, dz]| Vec3::new(x + dx * half, y, z + dz * half));
            mesh.triangle(middle, p, q);
        }
    }
    (mesh.vertices, mesh.indices)
}

/// The directions round an arc from `from` to `to`, unit vectors at most a quarter turn apart, both included (bar
/// `from` when `out` already ends there), by halving it [`ARC_HALVINGS`] times: square roots and sums alone, so
/// every machine finds the same points.
fn arc(from: [f32; 2], to: [f32; 2], out: &mut Vec<[f32; 2]>) {
    fn halve(from: [f32; 2], to: [f32; 2], times: u32, out: &mut Vec<[f32; 2]>) {
        if times == 0 {
            out.push(to);
            return;
        }
        let [x, z] = [from[0] + to[0], from[1] + to[1]];
        let length = (x * x + z * z).sqrt();
        let middle = [x / length, z / length];
        halve(from, middle, times - 1, out);
        halve(middle, to, times - 1, out);
    }
    if out.last() != Some(&from) {
        out.push(from);
    }
    halve(from, to, ARC_HALVINGS, out);
}

/// A mesh's triangles as [`river_ice`] gathers them, each facing up, a sliver the physics world wouldn't take left
/// out.
#[derive(Default)]
struct IceMesh {
    vertices: Vec<Vec3>,
    indices: Vec<[u32; 3]>,
}

impl IceMesh {
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        let normal = (b - a).cross(c - a);
        if normal.length_squared() < MIN_TRIANGLE_AREA * MIN_TRIANGLE_AREA {
            return;
        }
        let first = self.vertices.len() as u32;
        self.vertices.extend(if normal.y > 0.0 { [a, b, c] } else { [a, c, b] });
        self.indices.push([first, first + 1, first + 2]);
    }
}

/// A terrain's field in the collision world (M6 W12b): a [`HeightField`] a cell, in the field's cell order, with
/// IDs from `first`, each in [`Group::World`] alone, so no climb cast ever takes it for a face
/// (`Group::Climbable` is a tag on scenery a document chooses). A cell's collider stands at its −X −Z corner,
/// unrotated, with every sample's height and the holes as cooked: the field's 16-bit values are copied once,
/// into the shared lists a navmesh's [`TerrainHeights`] reads too (M6 W12c), never decoded here, and
/// [`HeightField::height`] decodes them by the cook's own rule
/// ([`sapphire_zone::terrain::metres`]). One collider a cell, so the statics' tree culls cells and a sweep walks
/// only the squares of the cells it reaches.
pub fn terrain_colliders(
    field: &ArchivedCookedTerrainField,
    first: ColliderId,
) -> impl Iterator<Item = StaticCollider> + '_ {
    let (side, spacing) = (field.side.to_native(), field.spacing.to_native());
    let size = (side - 1) as f32 * spacing;
    let (height_min, height_max) = (field.height_min.to_native(), field.height_max.to_native());
    field.cells.iter().zip(first.0..).map(move |(cell, id)| {
        let [x, z] = cell.coord();
        StaticCollider {
            id: ColliderId(id),
            shape: StaticShape::HeightField(HeightField {
                spacing,
                columns: side,
                rows: side,
                height_min,
                height_max,
                heights: cell.heights.iter().map(|value| value.to_native()).collect::<Arc<[u16]>>(),
                holes: cell.holes.iter().map(|word| word.to_native()).collect::<Arc<[u32]>>(),
            }),
            pose: Pose::at(Vec3::new(x as f32 * size, 0.0, z as f32 * size)),
            memberships: Group::World.mask(),
        }
    })
}

/// A terrain zone's ground heights for its navmesh's ground polygons (M6 W12c), read from the collision world's
/// own fields: it holds a clone of each cell's [`HeightField`] from [`terrain_colliders`], whose heights and
/// holes are shared, so it adds no copy of them, keeps none of the zone's bytes and reads nothing unchecked.
/// [`Self::height_at`] answers what the cooked field's own `height_at`
/// ([`ArchivedCookedTerrainField::height_at`]) answers, to the bit (held by `sapphire_pipeline`'s terrain tests).
#[derive(Clone, Debug)]
pub struct TerrainHeights {
    /// A cell's size, in metres: its samples less one, times the spacing.
    size: f32,
    /// By coordinate `[x, z]`, ascending, as the cook sorts the field's cells.
    cells: Vec<([i32; 2], HeightField)>,
}

impl TerrainHeights {
    /// From the statics [`zone_statics`] made of a zone's colliders, its terrain `field` and its ice: the field's
    /// cells are its height fields, after the set's colliders and before the ice, in its cell order. `None` if
    /// they aren't the field's, which `zone_statics` never gives; a zone loading with `None` and ground polygons is
    /// refused by [`ZoneGround::from_cooked`], as one without terrain is.
    #[must_use]
    pub fn new(field: &ArchivedCookedTerrainField, statics: &[StaticCollider]) -> Option<Self> {
        let size = (field.side.to_native() - 1) as f32 * field.spacing.to_native();
        // A set's colliders are never height fields, so the first is the field's first cell.
        let first = statics
            .iter()
            .position(|collider| matches!(collider.shape, StaticShape::HeightField(_)))
            .unwrap_or(statics.len());
        let cells = field
            .cells
            .iter()
            .zip(statics.get(first..first + field.cells.len())?)
            .map(|(cell, collider)| match &collider.shape {
                StaticShape::HeightField(shape) => Some((cell.coord(), shape.clone())),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { size, cells })
    }

    /// The ground's height at `(x, z)`, in metres, on the cell's squares' triangles; `None` over a hole, off
    /// the terrain, or where `x` or `z` isn't finite. The cooked field's arithmetic, step for step: the cell by
    /// `floor(x / size)`, then [`HeightField::height_at`] at the point less the cell's corner.
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let (cx, cz) = ((x / self.size).floor(), (z / self.size).floor());
        let fits = |value: f32| value.is_finite() && value >= i32::MIN as f32 && value < i32::MAX as f32;
        if !(fits(cx) && fits(cz)) {
            return None;
        }
        let index = self.cells.binary_search_by_key(&[cx as i32, cz as i32], |(coord, _)| *coord).ok()?;
        self.cells[index].1.height_at(x - cx * self.size, z - cz * self.size)
    }
}

impl sapphire_nav::GroundHeights for TerrainHeights {
    fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        TerrainHeights::height_at(self, x, z)
    }
}

/// A terrain cell's ground as a brush left it (M6 W14b): what a cooked field holds of a cell
/// (`sapphire_zone::terrain::field_cell`), its heights whole and its holes' words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerrainCellEdit {
    /// `[x, z]`.
    pub cell: [i32; 2],
    pub heights: Vec<u16>,
    pub holes: Vec<u32>,
}

/// Takes `cells` into `physics`' terrain (M6 W14b): each cell's collider, the height field standing at its −X −Z
/// corner as [`terrain_colliders`] posed it, takes the cell's new heights and holes, its spacing, size and range
/// kept, all in one rebuild of the statics' tree ([`PhysicsWorld::replace_height_fields`]). A cell no field stands
/// on (a world without terrain, or a cell past it) is passed over. All or none: a refusal changes nothing. Returns
/// how many colliders it replaced. Allocates: between steps only.
pub fn replace_terrain_cells(
    physics: &mut PhysicsWorld,
    cells: &[TerrainCellEdit],
) -> Result<u32, WorldError> {
    let mut found = Vec::with_capacity(cells.len());
    for edit in cells {
        let at = |field: &HeightField| {
            let size = (field.columns - 1) as f32 * field.spacing;
            Vec3::new(edit.cell[0] as f32 * size, 0.0, edit.cell[1] as f32 * size)
        };
        let standing = physics.statics().find_map(|view| match view.geometry {
            StaticGeometryView::HeightField(field) if view.pose == Pose::at(at(field)) => {
                Some((view.id, field))
            }
            _ => None,
        });
        let Some((id, field)) = standing else { continue };
        let words = HeightField::hole_words(field.columns, field.rows);
        if edit.heights.len() != (field.columns * field.rows) as usize || edit.holes.len() != words {
            let problem = format!(
                "cell ({}, {})'s edit holds {} heights and {} hole words, where its field holds {} and {words}",
                edit.cell[0],
                edit.cell[1],
                edit.heights.len(),
                edit.holes.len(),
                field.columns * field.rows,
            );
            return Err(WorldError::InvalidCollider { id, problem });
        }
        let field = HeightField {
            heights: edit.heights.as_slice().into(),
            holes: edit.holes.as_slice().into(),
            ..field.clone()
        };
        found.push((id, field));
    }
    let replaced = found.len() as u32;
    physics.replace_height_fields(found)?;
    Ok(replaced)
}

/// A row of a simulation's shelf: what [`Simulation::add_zone`](crate::Simulation::add_zone) gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ZoneId(u16);

impl ZoneId {
    /// The row a run's `add_zone`s gave it, from a replay's file or a script.
    #[must_use]
    pub const fn from_raw(raw: u16) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn raw(self) -> u16 {
        self.0
    }
}

/// Where a traveller arrives: a zone on the shelf, and which of its spawners, in [`ZoneGround::spawner`]'s order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ZoneEntry {
    pub zone: ZoneId,
    pub spawner: u16,
}

impl ZoneEntry {
    /// As a replay's file holds it.
    #[must_use]
    pub const fn to_raw(self) -> u32 {
        (self.zone.0 as u32) << 16 | self.spawner as u32
    }

    /// From what [`Self::to_raw`] gave.
    #[must_use]
    pub const fn from_raw(raw: u32) -> Self {
        Self { zone: ZoneId((raw >> 16) as u16), spawner: raw as u16 }
    }
}

/// Why a zone's bytes make no [`ZoneGround`].
#[derive(Debug, thiserror::Error)]
pub enum ZoneLoadError {
    #[error(transparent)]
    Zone(#[from] ZoneError),
    #[error("its {what} {id} wasn't there to read")]
    NotLoaded { what: &'static str, id: AssetId },
    #[error(transparent)]
    Colliders(#[from] ColliderError),
    #[error(transparent)]
    World(#[from] WorldError),
    #[error(transparent)]
    NavMesh(#[from] NavMeshError),
}

/// Why an entry changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ZoneEntryError {
    #[error("no zone {} is on the shelf", .0.0)]
    UnknownZone(ZoneId),
    #[error("zone {} has no spawner {spawner}", .zone.0)]
    UnknownSpawner { zone: ZoneId, spawner: u16 },
    #[error("actor {} isn't alive to travel", .0.raw())]
    NoTraveller(ActorId),
    #[error("a timeline is playing, whose cast wouldn't be here")]
    TimelinePlaying,
}

/// A place a zone can be arrived at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SimSpawner {
    /// The hash of its name.
    id: u64,
    position: Vec3,
    yaw: f32,
}

/// What a simulation runs on while it's in a zone: see the [module docs](self).
pub struct ZoneGround {
    asset: AssetId,
    /// The pack it's in, for what stands a show beside this. No part of what it hashes.
    pack: String,
    digest: u64,
    /// Statics alone, while it's waiting on the shelf: its bodies are the simulation's.
    physics: PhysicsWorld,
    navigation: Option<SimNavigation>,
    /// By ascending ID, as the cook sorted them, so a row's index doesn't hang on the document's order.
    spawners: Vec<SimSpawner>,
    /// The zone's cooked bytes, then its encounters', until [`Simulation::add_zone`](crate::Simulation::add_zone)
    /// builds [`Self::zone`] from them and lets them go.
    cooked: Vec<(AssetId, AlignedVec<16>)>,
    /// Its triggers, encounters and checkpoints, built for the simulation's cast as it went on the shelf:
    /// an entry swaps them in with the statics, and back as it leaves, so they keep what they've done. `None`
    /// before the shelf has it, and while it's the zone the simulation is in.
    zone: Option<SimZone>,
    /// [`SimZone`]'s part of the tables hash, which stays with the row wherever its zone is.
    tables: u64,
}

impl std::fmt::Debug for ZoneGround {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZoneGround")
            .field("asset", &self.asset)
            .field("digest", &self.digest)
            .field("statics", &self.physics.static_count())
            .field("spawners", &self.spawners.len())
            .finish_non_exhaustive()
    }
}

impl ZoneGround {
    /// From the cooked zone `asset`'s bytes, and `read`, which finds what it references: its colliders and
    /// its navmesh. All of them must start 16-byte aligned, as the asset server holds them. `pack` is the
    /// pack a show finds it in.
    pub fn from_cooked<'a>(
        asset: AssetId,
        pack: &str,
        zone: &'a [u8],
        mut read: impl FnMut(AssetId) -> Option<&'a [u8]>,
    ) -> Result<Self, ZoneLoadError> {
        let archived = Zone::read(zone)?;
        let digest = archived.simulation_digest(&mut read)?;
        let simulation = &archived.simulation;
        let set = match simulation.colliders.as_ref().copied() {
            Some(id) => {
                let bytes = read(id).ok_or(ZoneLoadError::NotLoaded { what: "colliders", id })?;
                Some(ColliderSet::read(bytes)?)
            }
            None => None,
        };
        let statics = zone_statics(set, simulation.terrain.as_ref(), &simulation.water)?;
        // Over terrain, its navmesh's ground polygons stand at the collision world's own heights.
        let ground = simulation.terrain.as_ref().and_then(|field| TerrainHeights::new(field, &statics));
        debug_assert!(
            simulation.terrain.is_none() || ground.is_some(),
            "zone_statics puts the field's cells after the set's"
        );
        let physics = PhysicsWorld::new(statics, 0)?;
        let navigation = match simulation.navigation.as_ref().copied() {
            Some(id) => {
                let bytes = read(id).ok_or(ZoneLoadError::NotLoaded { what: "navmesh", id })?;
                let navigation = SimNavigation::new(bytes)?;
                Some(match ground {
                    Some(ground) => navigation.with_ground_heights(Arc::new(ground)),
                    // No heights (a zone without terrain): ground polygons would stand on their planes, which
                    // `Simulation::set_navigation` refuses too.
                    None => match navigation.ground_polygons() {
                        0 => navigation,
                        ground => return Err(NavMeshError::GroundHeights { ground }.into()),
                    },
                })
            }
            None => None,
        };
        let aligned = |bytes: &[u8]| {
            let mut aligned = AlignedVec::<16>::with_capacity(bytes.len());
            aligned.extend_from_slice(bytes);
            aligned
        };
        // What its triggers and encounters are built from, and their digest reads: its encounters, and
        // its colliders.
        let mut cooked = Vec::with_capacity(simulation.encounters.len() + 2);
        cooked.push((asset, aligned(zone)));
        let colliders = simulation.colliders.as_ref().copied().map(|id| (id, "colliders"));
        let encounters = simulation.encounters.iter().map(|id| (*id, "encounter"));
        for (id, what) in colliders.into_iter().chain(encounters) {
            let bytes = read(id).ok_or(ZoneLoadError::NotLoaded { what, id })?;
            cooked.push((id, aligned(bytes)));
        }
        let spawners = simulation
            .spawners
            .iter()
            .map(|spawner| SimSpawner {
                id: spawner.id.to_native(),
                position: Vec3::from(spawner.position()),
                yaw: spawner.yaw(),
            })
            .collect();
        Ok(Self {
            asset,
            pack: pack.to_owned(),
            digest,
            physics,
            navigation,
            spawners,
            cooked,
            zone: None,
            tables: 0,
        })
    }

    /// Builds its triggers, encounters and checkpoints for `cast` from the bytes it kept, and lets those go:
    /// what [`Simulation::add_zone`](crate::Simulation::add_zone) does as it shelves it.
    pub(crate) fn build_zone(
        &mut self,
        cast: ZoneCast<'_>,
        library: &MoveLibrary,
    ) -> Result<(), ZoneStartError> {
        let Some(((_, own), rest)) = self.cooked.split_first() else { return Ok(()) };
        let built = SimZone::new(Zone::read(own)?, cast, library, |id| {
            rest.iter().find(|(held, _)| *held == id).map(|(_, bytes)| bytes.as_slice())
        })?;
        self.tables = built.tables();
        self.zone = Some(built);
        self.cooked = Vec::new();
        Ok(())
    }

    /// Its triggers, encounters and checkpoints, while it waits on the shelf.
    #[must_use]
    pub fn zone(&self) -> Option<&SimZone> {
        self.zone.as_ref()
    }

    /// Its navigation, while it waits on the shelf: over terrain, its ground polygons stand at the field's
    /// heights (M6 W12c).
    #[must_use]
    pub fn navigation(&self) -> Option<&SimNavigation> {
        self.navigation.as_ref()
    }

    /// The zone asset it came from.
    #[must_use]
    pub fn asset(&self) -> AssetId {
        self.asset
    }

    /// The pack it's in.
    #[must_use]
    pub fn pack(&self) -> &str {
        &self.pack
    }

    /// The ID of spawner `index`, the hash of its name.
    #[must_use]
    pub fn spawner_id(&self, index: u16) -> Option<u64> {
        self.spawners.get(usize::from(index)).map(|spawner| spawner.id)
    }

    /// A hash of what the simulation sees of it: `ArchivedZone::simulation_digest`.
    #[must_use]
    pub fn digest(&self) -> u64 {
        self.digest
    }

    /// Which spawner has this ID, the hash of its name: what an exit's `arrive` holds.
    #[must_use]
    pub fn spawner(&self, id: u64) -> Option<u16> {
        let at = self.spawners.binary_search_by_key(&id, |spawner| spawner.id).ok()?;
        u16::try_from(at).ok()
    }
}

/// The zones a simulation can enter, and which it's in. A resource.
#[derive(Resource, Default)]
pub(crate) struct ZoneShelf {
    /// A removed row stays, so the others keep their IDs, until an added zone takes it.
    rows: Vec<Option<ZoneGround>>,
    current: Option<ZoneId>,
}

impl ZoneShelf {
    /// Every zone on the shelf as it was built, for a fight that starts over: none has done anything.
    pub(crate) fn restart(&mut self) {
        for zone in self.rows.iter_mut().flatten().filter_map(|row| row.zone.as_mut()) {
            zone.restart();
        }
    }

    pub(crate) fn add(&mut self, zone: ZoneGround) -> ZoneId {
        let at = self.rows.iter().position(Option::is_none).unwrap_or(self.rows.len());
        if at == self.rows.len() {
            self.rows.push(None);
        }
        self.rows[at] = Some(zone);
        ZoneId(u16::try_from(at).expect("far fewer zones than that"))
    }

    /// Takes a zone off the shelf, unless it's the one it's in, and says whether it did.
    pub(crate) fn remove(&mut self, id: ZoneId) -> bool {
        if self.current == Some(id) {
            return false;
        }
        self.rows.get_mut(usize::from(id.0)).is_some_and(|row| row.take().is_some())
    }

    pub(crate) fn current(&self) -> Option<ZoneId> {
        self.current
    }

    pub(crate) fn row(&self, id: ZoneId) -> Option<&ZoneGround> {
        self.rows.get(usize::from(id.0))?.as_ref()
    }

    /// The row holding this asset.
    pub(crate) fn find(&self, asset: AssetId) -> Option<ZoneId> {
        let at = self.rows.iter().flatten().position(|zone| zone.asset == asset)?;
        let row = self.rows.iter().enumerate().filter(|(_, row)| row.is_some()).nth(at)?.0;
        u16::try_from(row).ok().map(ZoneId)
    }

    /// For [`Simulation::tables_hash`](crate::Simulation::tables_hash): each row's digest, and what its
    /// triggers and encounters were built from. An empty shelf writes nothing.
    pub(crate) fn write_digests(&self, hasher: &mut StateHasher) {
        if self.rows.is_empty() {
            return;
        }
        hasher.u32(self.rows.len() as u32);
        for row in &self.rows {
            hasher.u64(row.as_ref().map_or(0, ZoneGround::digest));
            hasher.u64(row.as_ref().map_or(0, |row| row.tables));
        }
    }

    /// For the state checksum: which zone it's in, once it's in one.
    pub(crate) fn write_state(&self, hasher: &mut StateHasher) {
        if let Some(zone) = self.current.and_then(|current| self.row(current)) {
            hasher.u64(zone.digest);
        }
    }
}

/// Checks an entry can happen, and returns where it stands whoever travels. Changes nothing.
pub(crate) fn check_entry(
    world: &World,
    entry: ZoneEntry,
    traveller: ActorId,
) -> Result<(Vec3, f32), ZoneEntryError> {
    let zone =
        world.resource::<ZoneShelf>().row(entry.zone).ok_or(ZoneEntryError::UnknownZone(entry.zone))?;
    let spawner = zone
        .spawners
        .get(usize::from(entry.spawner))
        .ok_or(ZoneEntryError::UnknownSpawner { zone: entry.zone, spawner: entry.spawner })?;
    if world.resource::<ActorTable>().entity(traveller).is_none() {
        return Err(ZoneEntryError::NoTraveller(traveller));
    }
    if world.resource::<TimelineRun>().progress().is_some() {
        return Err(ZoneEntryError::TimelinePlaying);
    }
    Ok((spawner.position, spawner.yaw))
}

/// Puts the zone's statics and navmesh where the simulation reads them, and those of the one it was in back
/// on that one's row. What the simulation started on, which no row holds, stays in the current row's place.
pub(crate) fn swap_in(world: &mut World, entry: ZoneEntry) {
    world.resource_scope(|world, mut shelf: Mut<'_, ZoneShelf>| {
        let shelf = &mut *shelf;
        let (to, from) = (usize::from(entry.zone.0), shelf.current.map(|id| usize::from(id.0)));
        if from == Some(to) {
            return;
        }
        let incoming = shelf.rows[to].as_mut().expect("checked before anything changed");
        world.resource_mut::<CharacterWorld>().swap_statics(&mut incoming.physics);
        let leaving = world.remove_resource::<SimNavigation>();
        if let Some(navigation) = incoming.navigation.take() {
            world.insert_resource(navigation);
        }
        // What the zone left had done goes back to its row with it, less the fights the entry's despawns
        // ended (`SimZone::left`); a zone the simulation started in, which no row holds, is done with.
        let left = world.remove_resource::<SimZone>().map(|mut zone| {
            zone.left();
            zone
        });
        if let Some(zone) = incoming.zone.take() {
            world.insert_resource(zone);
        }
        if let Some(from) = from {
            let (low, high) = shelf.rows.split_at_mut(from.max(to));
            if let (Some(a), Some(b)) = (low[from.min(to)].as_mut(), high[0].as_mut()) {
                std::mem::swap(&mut a.physics, &mut b.physics);
            }
            if let Some(row) = shelf.rows[from].as_mut() {
                row.navigation = leaving;
                row.zone = left;
            }
        }
        shelf.current = Some(entry.zone);
    });
    // A path is polygons of the navmesh it was found on, so none outlives it: a brain finds its way again
    // on the one it's on now (M3 P3). By the table, since a query's state would allocate.
    for index in 0..world.resource::<ActorTable>().len() {
        let Some((_, entity)) = world.resource::<ActorTable>().iter().nth(index) else { break };
        if let Some(mut path) = world.get_mut::<WalkPath>(entity) {
            *path = WalkPath::default();
        }
    }
}

/// What [`place`] does with an actor's capsule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Capsule {
    /// A new one there, and its hurtboxes gone until its next move asks: a zone's entry, whose collision
    /// world changed under it. Allocates, as the entry does anyway.
    Anew,
    /// The one it has, moved there in the world it's in: a teleport, which takes nothing from the heap
    /// (M3 B4). Its hurtboxes follow as its next step places them.
    Moved,
}

/// Stands an actor at `position`, facing `yaw`, as if it had always been there, and counts it for
/// presentation; false for one that isn't alive. See [`Simulation::teleport`](crate::Simulation::teleport).
pub(crate) fn place(world: &mut World, actor: ActorId, position: Vec3, yaw: f32, capsule: Capsule) -> bool {
    let Some(entity) = world.resource::<ActorTable>().entity(actor) else { return false };
    let on_field = !world.resource::<Party>().is_off_field(actor);
    world.resource_mut::<HitQuery>().forget_actor(actor);
    let mut entry = world.entity_mut(entity);
    if let Some(mut controls) = entry.get_mut::<Controls>() {
        *controls = Controls::default();
    }
    let now = entry.get::<EntityClock>().map(|clock| clock.0.now());
    let mut set = None;
    if let Some(mut runner) = entry.get_mut::<MoveRunner>() {
        runner.running = None;
        runner.drop_forced();
        runner.counter = None;
        if let Some(now) = now {
            runner.cursor = now;
        }
        set = runner.set();
    }
    if let Some(mut ring) = entry.get_mut::<IntentRing>() {
        ring.reset();
    }
    if let Some(mut output) = entry.get_mut::<MoveOutput>() {
        *output = MoveOutput::default();
    }
    if let Some(mut fighter) = entry.get_mut::<Fighter>() {
        fighter.stop_slide();
    }
    if let Some(mut teleports) = entry.get_mut::<Teleports>() {
        teleports.0 = teleports.0.wrapping_add(1);
    }
    // Its way led from where it was (M3 P3).
    if let Some(mut path) = entry.get_mut::<WalkPath>() {
        *path = WalkPath::default();
    }
    let transform = ActorTransform { position, yaw };
    if let Some(mut placed) = entry.get_mut::<ActorTransform>() {
        *placed = transform;
    }
    let profile = entry.get::<CharacterController>().and_then(CharacterController::profile);
    if capsule == Capsule::Moved {
        if let Some(mut standing) = entry.get_mut::<CharacterController>() {
            standing.state = ControllerState::default();
            standing.drive = ControllerDrive::NONE;
        }
        // What moves it, whose capsule this is. One off the field has none to move, and gets one where it
        // stands as it comes on.
        let movement = set.and_then(|set| world.resource::<MoveLibrary>().movement(set)).copied();
        let resolved = movement
            .or_else(|| profile.and_then(|id| world.resource::<CharacterWorld>().profile(id)).copied());
        if on_field && let Some(resolved) = resolved {
            let body = resolved.body(actor_body(actor), position, yaw);
            let _ = world.resource_mut::<CharacterWorld>().physics_mut().set_body_pose(body.id, body.pose);
        }
        return true;
    }
    world.resource_scope(|world, mut characters: Mut<'_, CharacterWorld>| {
        let library = world.resource::<MoveLibrary>();
        let movement = set.and_then(|set| library.movement(set));
        // Its hurtboxes come back as its next move asks. One off the field has no bodies, and gets them as
        // it comes on.
        characters.despawned(actor);
        let controller = if on_field {
            characters.spawned(actor, profile, movement, &transform)
        } else {
            CharacterController::default()
        };
        if let Some(mut standing) = world.get_mut::<CharacterController>(entity) {
            if on_field {
                *standing = controller;
            } else {
                standing.state = ControllerState::default();
                standing.drive = ControllerDrive::NONE;
            }
        }
    });
    true
}

/// What whoever travelled was doing about those who stayed behind, who are gone: its aim and its brain's.
pub(crate) fn forget_who_stayed(world: &mut World, actor: ActorId) {
    let Some(entity) = world.resource::<ActorTable>().entity(actor) else { return };
    let mut entry = world.entity_mut(entity);
    if let Some(mut target) = entry.get_mut::<WarpTarget>() {
        *target = WarpTarget::None;
    }
    if let Some(mut brain) = entry.get_mut::<Brain>() {
        *brain = Brain::default();
    }
}

#[cfg(test)]
mod terrain_tests {
    use sapphire_core::alloc;
    use sapphire_nav::{Path, Reach, Steer};
    use sapphire_navmesh::{NO_NEIGHBOUR, NavMesh};
    use sapphire_serialize::rkyv;
    use sapphire_zone::terrain::{CookedFieldCell, CookedTerrainField, hole_words};

    use super::*;

    /// Over terrain, a walk's paths and locations read the ground polygons' heights from the collision world's
    /// fields in the step ([`TerrainHeights::height_at`]), and allocate nothing once warm (M6 W12c).
    #[test]
    fn a_walk_over_terrain_allocates_nothing() {
        if !alloc::PER_THREAD_COUNTS {
            return;
        }
        // One 16 m cell rising along X, about a metre a sample.
        let side = 17;
        let heights = (0..side).flat_map(|_| (0..side).map(|i| (i * 1_000) as u16)).collect();
        let cell = CookedFieldCell { coord: [0, 0], heights, holes: vec![0; hole_words(side)] };
        let field =
            CookedTerrainField { spacing: 1.0, side, height_min: 0.0, height_max: 64.0, cells: vec![cell] };
        let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&field).expect("archives");
        let archived =
            rkyv::access::<ArchivedCookedTerrainField, rkyv::rancor::Error>(&bytes).expect("reads");
        let statics = zone_statics(None, Some(archived), &[]).expect("good");
        let ground = TerrainHeights::new(archived, &statics).expect("a field a cell");
        // Two ground quads side by side over it, their planes flat at 0 m, metres under the rising ground.
        let mut mesh =
            NavMesh { cell_size: 1.0, cell_height: 1.0, polygon_starts: vec![0, 4, 8], ..NavMesh::default() };
        mesh.vertices.extend([[1, 0, 1], [1, 0, 15], [8, 0, 15], [8, 0, 1], [15, 0, 15], [15, 0, 1]]);
        mesh.corners.extend([0, 1, 2, 3, 3, 2, 4, 5]);
        mesh.neighbours.extend([
            NO_NEIGHBOUR,
            NO_NEIGHBOUR,
            1,
            NO_NEIGHBOUR,
            0,
            NO_NEIGHBOUR,
            NO_NEIGHBOUR,
            NO_NEIGHBOUR,
        ]);
        mesh.set_ground(0, true);
        mesh.set_ground(1, true);
        let cooked = mesh.to_cooked().expect("writes");
        let mut navigation =
            SimNavigation::new(&cooked).expect("reads").with_ground_heights(Arc::new(ground.clone()));
        let at = |x: f32| Vec3::new(x, ground.height_at(x, 8.0).expect("ground"), 8.0);
        let (mut path, to) = (Path::new(), at(14.0));
        let warm = navigation.navigation_mut().follow(&mut path, at(2.0), to);
        assert!(matches!(warm, Steer::Walk(_)), "{warm:?}");
        let (found, counts) = alloc::count_in_scope(|| {
            let mut found = 0;
            for k in 0..=10 {
                let here = at(2.0 + k as f32);
                let _ = navigation.navigation_mut().follow(&mut path, here, to);
                let location = navigation.navigation().graph().locate(here, Reach::CHARACTER);
                found += usize::from(location.is_some_and(|location| location.position.y == here.y));
            }
            found
        });
        assert_eq!(found, 11, "every point is found at the ground's height");
        assert_eq!(counts.allocations, 0, "a walk over terrain allocated");
    }

    /// A brush's edit taken between steps (M6 W14b): the next step's world meets the cell's new ground and the
    /// other cell's as it was, the statics' digest moves `tables_hash` (what ends a recording) and the checksum (the
    /// physics world's canonical bytes carry the digest), against an unedited twin equal to it before, at the same
    /// tick; a cell past the terrain is passed over, an edit that finds no cell moves nothing, and an edit of the
    /// wrong size is refused with nothing changed.
    #[test]
    fn an_edited_cell_is_met_at_its_new_height_the_step_after() {
        use crate::{SimConfig, Simulation, TickActions};

        // Two 16 m cells side by side along X, flat at 8 m over 0 to 64 m.
        let side = 17;
        let flat = |coord: [i32; 2]| CookedFieldCell {
            coord,
            heights: vec![u16::MAX / 8; (side * side) as usize],
            holes: vec![0; hole_words(side)],
        };
        let field = CookedTerrainField {
            spacing: 1.0,
            side,
            height_min: 0.0,
            height_max: 64.0,
            cells: vec![flat([0, 0]), flat([1, 0])],
        };
        let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&field).expect("archives");
        let archived =
            rkyv::access::<ArchivedCookedTerrainField, rkyv::rancor::Error>(&bytes).expect("reads");
        let world = || {
            let mut sim = Simulation::new(SimConfig { max_actors: 4, ..SimConfig::default() });
            let statics = zone_statics(None, Some(archived), &[]).expect("good");
            sim.set_physics_world(PhysicsWorld::new(statics, sim.body_capacity()).expect("builds"))
                .expect("takes it");
            sim.step(&TickActions::NEUTRAL);
            sim
        };
        let (mut sim, mut twin) = (world(), world());
        let tables = sim.tables_hash();
        assert_eq!((sim.tick(), sim.checksum()), (twin.tick(), twin.checksum()), "twins before the edit");
        let down = |sim: &Simulation, x: f32| sim.physics().floor_below(Vec3::new(x, 60.0, 8.0), 64.0);
        let metres = |value: u16| sapphire_zone::terrain::metres(value, 0.0, 64.0);
        assert_eq!(down(&sim, 24.0), Some(metres(u16::MAX / 8)));

        // Cell (1, 0) raised to 24 m, with a hole at its square (3, 8); cell (5, 5) lies past the terrain.
        let mut raised = TerrainCellEdit {
            cell: [1, 0],
            heights: vec![u16::MAX / 64 * 24; (side * side) as usize],
            holes: vec![0; hole_words(side)],
        };
        let square = 8 * (side - 1) + 3;
        raised.holes[(square / 32) as usize] |= 1 << (square % 32);
        let past = TerrainCellEdit { cell: [5, 5], ..raised.clone() };
        let torn = TerrainCellEdit { heights: vec![0; 3], ..raised.clone() };
        assert!(sim.edit_terrain(&[raised.clone(), torn]).is_err());
        assert_eq!(sim.tables_hash(), tables, "a refusal changes nothing");
        assert_eq!(sim.edit_terrain(std::slice::from_ref(&past)).expect("takes it"), 0);
        assert_eq!(
            sim.tables_hash(),
            tables,
            "an edit that finds no cell moves nothing, so a recording goes on"
        );
        assert_eq!(
            sim.edit_terrain(&[raised.clone(), past]).expect("takes it"),
            1,
            "one collider, the other passed over"
        );
        sim.step(&TickActions::NEUTRAL);
        assert_eq!(down(&sim, 24.0), Some(metres(u16::MAX / 64 * 24)), "the new ground");
        assert_eq!(down(&sim, 8.0), Some(metres(u16::MAX / 8)), "the other cell as it was");
        assert_eq!(
            sim.physics().floor_below(Vec3::new(16.0 + 3.5, 60.0, 8.5), 64.0),
            None,
            "through the hole"
        );
        assert_ne!(sim.tables_hash(), tables, "a recording ends its file at it");
        twin.step(&TickActions::NEUTRAL);
        assert_eq!(twin.tables_hash(), tables);
        assert_eq!(sim.tick(), twin.tick());
        assert_ne!(sim.checksum(), twin.checksum(), "the checksum holds the statics' digest");
    }
}
