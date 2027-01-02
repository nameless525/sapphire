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
//! at the tick it came before (`ReplayCommand::EnterZone`), by the
//! shelf's row and the zone's spawner.
//!
//! **What pins it:** every row's digest goes in [`Simulation::tables_hash`](crate::Simulation::tables_hash),
//! so a replay refuses to start on zones that aren't the ones it recorded, and from the first entry the
//! current zone's goes in [`Simulation::checksum`](crate::Simulation::checksum), so the first tick a run
//! differs at says so if it's in another. A parked row contributes its progress, if any. A shelf
//! with no parked progress therefore keeps its original checksum layout.
//!
//! Nothing here runs in a step, so the shelf and a swap may allocate, but for [`TerrainHeights::height_at`],
//! which a navmesh's ground polygons read in the step (M6 W12c) and which allocates nothing: a binary search
//! of the cells and four decodes.

use std::sync::Arc;

use sapphire_colliders::document::MIN_TRIANGLE_AREA;
use sapphire_colliders::{ArchivedColliderSet, ColliderError};
use sapphire_ecs::prelude::*;
use sapphire_math::Vec3;
use sapphire_math::float_state::DefaultFloats;
use sapphire_navmesh::NavMeshError;
use sapphire_physics::{
    ColliderId, ColliderSet, Group, HeightField, PhysicsWorld, Pose, StaticCollider, StaticGeometryView,
    StaticShape, StaticView, WorldError,
};
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;
use sapphire_time::SimDuration;
use sapphire_zone::terrain::ArchivedCookedTerrainField;
use sapphire_zone::water::{ArchivedCookedWaterVolume, ArchivedWaterShape, WaterSurface};
use sapphire_zone::{Zone, ZoneError};

use crate::actions::Controls;
use crate::actors::{ActorId, ActorTable, Teleports};
use crate::brain::Brain;
use crate::checksum::StateHasher;
use crate::controller::{
    CharacterController, CharacterWorld, ControllerDrive, ControllerState, GroundMode, ResolvedProfile,
    TraversalMode, actor_body, drop_glide,
};
use crate::encounter::{SimZone, ZoneCast, ZoneStartError};
use crate::grabs::Grabs;
use crate::hits::HitQuery;
use crate::intents::IntentRing;
use crate::movement::ActorTransform;
use crate::moves::{MoveLibrary, MoveOutput, MoveRunner, WarpTarget};
use crate::navigation::{SimNavigation, WalkPath};
use crate::party::Party;
use crate::props::{self, PropMaker, Props};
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
                ArchivedWaterShape::River { points } => sapphire_zone::water::ice::river_ice(
                    &points.iter().map(|point| point.to_native()).collect::<Vec<_>>(),
                    MIN_TRIANGLE_AREA,
                ),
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

/// The upward triangles of a lake after removing slivers too small for the collision world.
#[must_use]
pub fn outline_triangles(outline: &[[f32; 2]]) -> Vec<[u32; 3]> {
    sapphire_zone::water::ice::outline_triangles(outline, MIN_TRIANGLE_AREA)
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

/// What `cells` change among the colliders `statics` gives each time it's asked, a world's in ID order (M6 W14b): each
/// cell's collider, the height field standing at its −X −Z corner as [`terrain_colliders`] posed it, with the cell's
/// new heights and holes, its spacing, size and range kept. A cell no field stands on (a world without terrain, or a
/// cell past it) is passed over. Allocates.
pub fn terrain_edits<'a, I: Iterator<Item = StaticView<'a>>>(
    statics: impl Fn() -> I,
    cells: &[TerrainCellEdit],
) -> Result<Vec<(ColliderId, HeightField)>, WorldError> {
    let mut found = Vec::with_capacity(cells.len());
    for edit in cells {
        let Some((id, field, _)) = cell_field(statics(), edit.cell) else { continue };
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
    Ok(found)
}

/// Takes `cells` into `physics`' terrain ([`terrain_edits`]), all in one rebuild of the statics' tree
/// ([`PhysicsWorld::replace_height_fields`]). All or none: a refusal changes nothing. Returns how many colliders it
/// replaced. Allocates: between steps only.
fn replace_terrain_cells(physics: &mut PhysicsWorld, cells: &[TerrainCellEdit]) -> Result<u32, WorldError> {
    let found = terrain_edits(|| physics.statics(), cells)?;
    let replaced = found.len() as u32;
    physics.replace_height_fields(found)?;
    Ok(replaced)
}

/// The height field standing at cell `cell`'s −X −Z corner, as [`terrain_colliders`] posed it, with that corner.
fn cell_field<'a>(
    mut statics: impl Iterator<Item = StaticView<'a>>,
    cell: [i32; 2],
) -> Option<(ColliderId, &'a HeightField, Vec3)> {
    let at = |field: &HeightField| {
        let size = (field.columns - 1) as f32 * field.spacing;
        Vec3::new(cell[0] as f32 * size, 0.0, cell[1] as f32 * size)
    };
    statics.find_map(|view| match view.geometry {
        StaticGeometryView::HeightField(field) if view.pose == Pose::at(at(field)) => {
            Some((view.id, field, at(field)))
        }
        _ => None,
    })
}

/// The ground of the cells `cells` name at `x`, `z`, as `physics` holds them: `None` off every one of them, over
/// a hole, or where no field stands. Read under one point, an actor's capsule's centre: a rim within its radius
/// beside its feet isn't read.
fn cells_ground(physics: &PhysicsWorld, cells: &[[i32; 2]], x: f32, z: f32) -> Option<f32> {
    cells.iter().find_map(|&cell| {
        let (_, field, corner) = cell_field(physics.statics(), cell)?;
        let size = (field.columns - 1) as f32 * field.spacing;
        let (u, v) = (x - corner.x, z - corner.z);
        let inside = (0.0..=size).contains(&u) && (0.0..=size).contains(&v);
        inside.then(|| field.height_at(u, v)).flatten().map(|height| height + corner.y)
    })
}

/// How far under the old ground an actor's feet may stand and still count as standing on it, and how far above
/// its feet the new ground must stand to lift it, in metres: the controller's skin and a step's settling, with
/// room. A raise of less is a step the controller takes itself.
const STOOD_ON: f32 = 0.05;

/// A cell live edits replaced (M6 W14d): its field as cooked, from before its first edit, and the samples the
/// latest edit gave it, by which a world is known to hold that edit (another zone's world at the same cell, or a
/// cook given anew, holds others).
#[derive(Clone, Debug)]
pub(crate) struct EditedCell {
    cell: [i32; 2],
    cooked: HeightField,
    now: Arc<[u16]>,
}

/// Where an actor placed at `feet` stands (M6 W14d): on an edited cell's ground, if the world holds that cell's
/// edit and the feet stand on the cell's cooked ground (within [`STOOD_ON`] of it, either way), or above it and
/// more than that under its edited ground; else at `feet`. So a spawner's or a checkpoint's cooked height stands
/// one on ground a push raised, rather than inside it, and on ground a push dug, rather than in the air over it;
/// one under the cooked ground (a cave) or well above it (in the air) stays. Read under the feet's point. The one
/// path every placement takes: a spawn (a wave's, a run's cast), a teleport, a checkpoint's return, a restart and
/// a zone's entry ([`place`]). It changes nothing in a simulation no live edit reached, so in no replay. Allocates
/// nothing.
pub(crate) fn on_edited_ground(characters: &CharacterWorld, feet: Vec3) -> Vec3 {
    for edited in &characters.edited {
        // The cell's square, from its cooked field, before any search of the statics.
        let size = (edited.cooked.columns - 1) as f32 * edited.cooked.spacing;
        let corner = Vec3::new(edited.cell[0] as f32 * size, 0.0, edited.cell[1] as f32 * size);
        let (u, v) = (feet.x - corner.x, feet.z - corner.z);
        if !((0.0..=size).contains(&u) && (0.0..=size).contains(&v)) {
            continue;
        }
        let Some((_, field, _)) = cell_field(characters.physics().statics(), edited.cell) else { continue };
        if !Arc::ptr_eq(&field.heights, &edited.now) {
            continue;
        }
        let (Some(cooked), Some(now)) = (edited.cooked.height_at(u, v), field.height_at(u, v)) else {
            return feet;
        };
        let (cooked, now) = (cooked + corner.y, now + corner.y);
        let on_cooked = (feet.y - cooked).abs() <= STOOD_ON;
        let buried = feet.y >= cooked && now > feet.y + STOOD_ON;
        if (on_cooked && (now - feet.y).abs() > STOOD_ON) || buried {
            return Vec3::new(feet.x, now, feet.z);
        }
        return feet;
    }
    feet
}

/// The live actors on the field with a capsule, each with where it stands.
fn standing_actors(world: &World) -> Vec<(ActorId, Entity, ActorTransform)> {
    let party = world.resource::<Party>();
    let table = world.resource::<ActorTable>();
    let on_field = |(actor, entity): &(ActorId, Entity)| {
        !party.is_off_field(*actor)
            && world.get::<CharacterController>(*entity).is_some_and(CharacterController::is_active)
    };
    let placed =
        |(actor, entity): (ActorId, Entity)| Some((actor, entity, *world.get::<ActorTransform>(entity)?));
    table.iter().filter(on_field).filter_map(placed).collect()
}

/// What stands `entity`'s capsule: its moves' movement, else its profile's, as [`place`] reads them.
fn resolved_profile(world: &World, entity: Entity) -> Option<ResolvedProfile> {
    let set = world.get::<MoveRunner>(entity).and_then(MoveRunner::set);
    let movement = set.and_then(|set| world.resource::<MoveLibrary>().movement(set)).copied();
    let profile = world.get::<CharacterController>(entity).and_then(CharacterController::profile);
    movement.or_else(|| profile.and_then(|id| world.resource::<CharacterWorld>().profile(id)).copied())
}

/// Stands `actor` on ground at height `ground` under its feet (M6 W14d), with no teleport: its feet and capsule
/// rise to it, its vertical speed goes and its controller stands grounded on level ground, and everything else
/// stays, its move, a forced move or hit reaction, its presses, what its swings and others' remember having hit,
/// its slide, path and a climb, so a fighter mid-swing swings on; a glide ends, as a landing ends it. Presentation sees no teleport: the lift is a
/// step's rise, interpolated.
fn lift(world: &mut World, actor: ActorId, entity: Entity, ground: f32) {
    let Some(mut placed) = world.get_mut::<ActorTransform>(entity) else { return };
    placed.position.y = ground;
    let transform = *placed;
    let resolved = resolved_profile(world, entity);
    // A live edit can move a diver all the way out of a pool before the next move decision.
    let still_swimming = world
        .get::<CharacterController>(entity)
        .is_some_and(|controller| crate::controller::in_water(controller.state.traversal))
        && resolved.as_ref().is_some_and(|profile| {
            let Some(zone) = world.get_resource::<SimZone>() else { return false };
            let physics = world.resource::<CharacterWorld>().physics();
            crate::controller::water_at(zone.water(), physics, &std::cell::Cell::new(0), transform.position)
                .is_some_and(|water| crate::controller::stays_in_water(&water, ground, profile))
        });
    if let Some(mut controller) = world.get_mut::<CharacterController>(entity) {
        controller.state.velocity.y = 0.0;
        controller.state.mode = GroundMode::Grounded;
        controller.state.ground_normal = Vec3::Y;
        // Stood on the ground, a glide ends, as a landing ends it; a climb keeps its hold.
        if controller.state.traversal == TraversalMode::Gliding {
            drop_glide(&mut controller.state);
        } else if still_swimming {
            controller.state.mode = GroundMode::Airborne;
        } else if crate::controller::in_water(controller.state.traversal) {
            controller.state.traversal = TraversalMode::None;
        }
    }
    if let Some(resolved) = resolved {
        let body = resolved.body(actor_body(actor), transform.position, transform.yaw);
        let _ = world.resource_mut::<CharacterWorld>().physics_mut().set_body_pose(body.id, body.pose);
    }
}

/// Takes `cells` into the world characters move in, as [`replace_terrain_cells`] does, then lifts every actor on
/// the field whose feet stood on the old ground of an edited cell (at most [`STOOD_ON`] under it, or over a hole
/// there) and are now more than that under its new ground onto the new ground at once (M6 W14d, [`lift`]): the
/// controller sweeps its capsule and never lifts one out of ground raised through it, so a raise past a step's
/// height under a fighter would leave it stuck, or walking inside the hill. One in a pit under a hole the edit
/// fills is stood on the new ground, which is better than sealing it in; one under the old ground elsewhere (a
/// cave) stays where it is; a lowered cell lets its actors fall onto it. The ground is read under the capsule's
/// centre alone. Each cell's cooked field is kept ([`EditedCell`]), so an actor placed later at a cooked height
/// stands on the edit ([`on_edited_ground`]). Only a live edit calls it, which no replay takes. Allocates, between
/// steps.
pub(crate) fn edit_terrain(world: &mut World, cells: &[TerrainCellEdit]) -> Result<u32, WorldError> {
    let coords: Vec<[i32; 2]> = cells.iter().map(|edit| edit.cell).collect();
    let standing: Vec<_> = {
        let physics = world.resource::<CharacterWorld>().physics();
        let stood = |(_, _, placed): &(ActorId, Entity, ActorTransform)| {
            let feet = placed.position;
            cells_ground(physics, &coords, feet.x, feet.z).is_none_or(|old| old <= feet.y + STOOD_ON)
        };
        standing_actors(world).into_iter().filter(stood).collect()
    };
    let mut characters = world.resource_mut::<CharacterWorld>();
    // Each cell's field as cooked, from before its first edit: a field an earlier edit made keeps its record.
    let mut records = Vec::with_capacity(coords.len());
    for &cell in &coords {
        let Some((_, field, _)) = cell_field(characters.physics().statics(), cell) else { continue };
        let earlier = characters.edited.iter().position(|edited| Arc::ptr_eq(&edited.now, &field.heights));
        records.push((cell, earlier, field.clone()));
    }
    let original = (characters.before_edits.is_none() && !records.is_empty())
        .then(|| Box::new(characters.physics().statics_copy()));
    let replaced = replace_terrain_cells(characters.physics_mut(), cells)?;
    if replaced == 0 {
        return Ok(0);
    }
    if original.is_some() {
        characters.before_edits = original;
    }
    for (cell, earlier, cooked) in records {
        let Some((_, field, _)) = cell_field(characters.physics().statics(), cell) else { continue };
        let now = Arc::clone(&field.heights);
        match earlier {
            Some(index) => characters.edited[index].now = now,
            None => characters.edited.push(EditedCell { cell, cooked, now }),
        }
    }
    for (actor, entity, placed) in standing {
        let feet = placed.position;
        let physics = world.resource::<CharacterWorld>().physics();
        let Some(ground) = cells_ground(physics, &coords, feet.x, feet.z) else { continue };
        if ground > feet.y + STOOD_ON {
            lift(world, actor, entity, ground);
        }
    }
    Ok(replaced)
}

/// A row of a simulation's shelf: what [`Simulation::add_zone`](crate::Simulation::add_zone) gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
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
    /// Statics and props, while it's waiting on the shelf: its bodies are the simulation's.
    physics: PhysicsWorld,
    /// Whose each of those props is.
    props: Props,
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
        // The terrain's cells and a river's ice are worked out here, before there's a collision world.
        let _floats = DefaultFloats::hold();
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
            props: Props::default(),
            navigation,
            spawners,
            cooked,
            zone: None,
            tables: 0,
        })
    }

    /// Builds its triggers, encounters and checkpoints for `cast` from the bytes it kept, and its props, by `maker`,
    /// and lets those bytes go: what [`Simulation::add_zone`](crate::Simulation::add_zone) does as it shelves it at
    /// `id`.
    pub(crate) fn build_zone(
        &mut self,
        cast: ZoneCast<'_>,
        library: &MoveLibrary,
        id: ZoneId,
        maker: &mut PropMaker,
    ) -> Result<(), ZoneStartError> {
        let Some(((_, own), rest)) = self.cooked.split_first() else { return Ok(()) };
        let own = Zone::read(own)?;
        let built = SimZone::new(own, cast, library, |id| {
            rest.iter().find(|(held, _)| *held == id).map(|(_, bytes)| bytes.as_slice())
        })?;
        maker.add_all(Some(id), (&mut self.physics, &mut self.props), props::of_zone(own))?;
        self.tables = built.tables();
        self.zone = Some(built);
        self.cooked = Vec::new();
        Ok(())
    }

    /// As it was built, for a fight that starts over.
    fn restart(&mut self) {
        let Self {
            // What was cooked.
            asset: _,
            pack: _,
            digest: _,
            spawners: _,
            cooked: _,
            tables: _,
            // Its searches were dropped as the fight left it.
            navigation: _,
            physics,
            props,
            zone,
        } = self;
        props.restart(physics);
        if let Some(zone) = zone {
            zone.restart();
        }
    }

    /// A zone of nothing but its statics, arrived at in one place.
    #[cfg(test)]
    pub(crate) fn bare(id: u8, physics: PhysicsWorld, position: Vec3) -> Self {
        Self {
            asset: AssetId::from_bytes([id; 16]),
            pack: String::new(),
            digest: physics.statics_digest(),
            physics,
            props: Props::default(),
            navigation: None,
            spawners: vec![SimSpawner { id: 1, position, yaw: 0.0 }],
            cooked: Vec::new(),
            zone: None,
            tables: 0,
        }
    }

    /// Its props, while it waits on the shelf.
    pub(crate) const fn props(&self) -> &Props {
        &self.props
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
        // The fight starts over in the zone it's in.
        let Self { rows, current: _ } = self;
        for row in rows.iter_mut().flatten() {
            row.restart();
        }
    }

    /// The row the next zone added takes.
    pub(crate) fn next(&self) -> ZoneId {
        let at = self.rows.iter().position(Option::is_none).unwrap_or(self.rows.len());
        ZoneId(u16::try_from(at).expect("far fewer zones than that"))
    }

    pub(crate) fn add(&mut self, zone: ZoneGround) -> ZoneId {
        let id = self.next();
        let at = usize::from(id.0);
        if at == self.rows.len() {
            self.rows.push(None);
        }
        self.rows[at] = Some(zone);
        id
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

    /// Which row has the world and the props of `zone`, or of what the simulation started on for `None`. The zone it's in
    /// has them in its [`CharacterWorld`], and its row those it started on.
    fn row_of(&self, zone: Option<ZoneId>) -> Option<usize> {
        if self.current == zone { None } else { zone.or(self.current).map(|row| usize::from(row.0)) }
    }

    /// The world and the props of a zone that waits here, or of what the simulation started on while that does.
    pub(crate) fn waiting(&mut self, zone: Option<ZoneId>) -> Option<(&mut PhysicsWorld, &mut Props)> {
        let at = self.row_of(zone)?;
        self.rows.get_mut(at)?.as_mut().map(|row| (&mut row.physics, &mut row.props))
    }

    /// The props [`Self::waiting`] has.
    pub(crate) fn waiting_props(&self, zone: Option<ZoneId>) -> Option<&Props> {
        self.rows.get(self.row_of(zone)?)?.as_ref().map(ZoneGround::props)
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

    /// The active zone's identity and any progress that will return on a later entry. The active
    /// zone's state is written separately, while its row holds no [`SimZone`].
    pub(crate) fn write_state(&self, hasher: &mut StateHasher) {
        if let Some(zone) = self.current.and_then(|current| self.row(current)) {
            hasher.u64(zone.digest);
        }
        for (index, row) in self.rows.iter().enumerate() {
            let Some(parked) = row.as_ref().and_then(ZoneGround::zone) else { continue };
            if parked.has_parked_progress() {
                hasher.bytes(b"parked");
                hasher.u32(index as u32);
                parked.write_state(hasher);
            }
        }
        // Props stay as they were left. A shelf without any writes nothing, as before there were any.
        for (index, row) in self.rows.iter().enumerate() {
            let Some(row) = row.as_ref().filter(|row| !row.physics.rigid_bodies().is_empty()) else {
                continue;
            };
            hasher.bytes(b"props");
            hasher.u32(index as u32);
            row.physics.write_canonical(&mut |bytes| hasher.bytes(bytes));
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
    if let Some(mut nav) = world.get_resource_mut::<SimNavigation>() {
        nav.navigation_mut().reset_searches();
    }
    world.resource_scope(|world, mut shelf: Mut<'_, ZoneShelf>| {
        let shelf = &mut *shelf;
        let (to, from) = (usize::from(entry.zone.0), shelf.current.map(|id| usize::from(id.0)));
        // Entry despawned the non-travellers even if we're standing on the same row. Abandon their
        // fights before the director mistakes their absence for a victory.
        if let Some(mut zone) = world.get_resource_mut::<SimZone>() {
            zone.left();
        }
        if from == Some(to) {
            return;
        }
        let incoming = shelf.rows[to].as_mut().expect("checked before anything changed");
        world.resource_mut::<CharacterWorld>().swap_statics(&mut incoming.physics, &mut incoming.props);
        let leaving = world.remove_resource::<SimNavigation>();
        if let Some(navigation) = incoming.navigation.take() {
            world.insert_resource(navigation);
        }
        let left = world.remove_resource::<SimZone>();
        if let Some(zone) = incoming.zone.take() {
            world.insert_resource(zone);
        }
        if let Some(from) = from {
            let (low, high) = shelf.rows.split_at_mut(from.max(to));
            if let (Some(a), Some(b)) = (low[from.min(to)].as_mut(), high[0].as_mut()) {
                std::mem::swap(&mut a.physics, &mut b.physics);
                std::mem::swap(&mut a.props, &mut b.props);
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

/// Whether `attacker` is still in the move that's its instance `swing`.
fn is_live(world: &World, attacker: ActorId, swing: u32) -> bool {
    let entity = world.resource::<ActorTable>().entity(attacker);
    let runner = entity.and_then(|entity| world.get::<MoveRunner>(entity));
    runner.and_then(|runner| runner.running).is_some_and(|running| running.serial == swing)
}

/// Stands an actor at `position`, facing `yaw`, as if it had always been there, and counts it for
/// presentation; false for one that isn't alive. See [`Simulation::teleport`](crate::Simulation::teleport).
pub(crate) fn place(world: &mut World, actor: ActorId, position: Vec3, yaw: f32, capsule: Capsule) -> bool {
    let Some(entity) = world.resource::<ActorTable>().entity(actor) else { return false };
    // On ground a live edit raised over the cook's (M6 W14d); unchanged in any simulation none reached.
    let position = on_edited_ground(world.resource::<CharacterWorld>(), position);
    let on_field = !world.resource::<Party>().is_off_field(actor);
    world.resource_mut::<HitQuery>().forget_swings(actor);
    // A swing still live where it arrives can't land on it twice, so only what's over is forgotten. One at a
    // time, since lending the hits out of the world takes from the heap.
    loop {
        let mut swings = world.resource::<HitQuery>().swings_on(actor);
        let over = swings.find(|&(attacker, swing)| !is_live(world, attacker, swing));
        drop(swings);
        let Some(over) = over else { break };
        world.resource_mut::<HitQuery>().forget_swing_on(actor, over);
    }
    let party = *world.resource::<Party>();
    world.resource_mut::<Grabs>().start_over(actor, &party);
    crate::body::cut(world, actor);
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
    // Preparing its jumps is how it was set up, not something it was doing, so that stays with it.
    let stood = ControllerState {
        jump_preparation: entry
            .get::<CharacterController>()
            .and_then(|standing| standing.state.jump_preparation)
            .map(|_| SimDuration::ZERO),
        ..ControllerState::default()
    };
    if capsule == Capsule::Moved {
        if let Some(mut standing) = entry.get_mut::<CharacterController>() {
            standing.state = stood;
            standing.drive = ControllerDrive::NONE;
        }
        // What moves it, whose capsule this is. One off the field has none to move, and gets one where it
        // stands as it comes on.
        let movement = set.and_then(|set| world.resource::<MoveLibrary>().movement(set)).copied();
        let resolved = movement
            .or_else(|| profile.and_then(|id| world.resource::<CharacterWorld>().profile(id)).copied());
        if on_field && let Some(resolved) = resolved {
            let body = resolved.body(actor_body(actor), position, yaw);
            let mut characters = world.resource_mut::<CharacterWorld>();
            let _ = characters.physics_mut().set_body_pose(body.id, body.pose);
            // Or it would hit the props where it now stands at the speed it had where it was.
            characters.tell_props(body.id, Vec3::ZERO);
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
            }
            standing.state = stood;
            standing.drive = ControllerDrive::NONE;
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

    /// A simulation on two flat 16 m cells at 8 m, `[0, 0]` and `[1, 0]`, with a controller profile, after a step;
    /// and an edit raising cell `[1, 0]` by `metres`, or digging it for less than none (M6 W14d).
    fn flat_terrain_run(metres: f32) -> (crate::Simulation, crate::ProfileId, TerrainCellEdit) {
        use crate::{SimConfig, Simulation, TickActions};

        let side = 17;
        let level = u16::MAX / 8;
        let flat = |coord: [i32; 2]| CookedFieldCell {
            coord,
            heights: vec![level; (side * side) as usize],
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
        let mut sim = Simulation::new(SimConfig { max_actors: 4, ..SimConfig::default() });
        let statics = zone_statics(None, Some(archived), &[]).expect("good");
        sim.set_physics_world(PhysicsWorld::new(statics, sim.body_capacity()).expect("builds"))
            .expect("takes it");
        let profile =
            sim.add_controller_profile(&crate::ControllerProfile::default()).expect("a good profile");
        sim.step(&TickActions::NEUTRAL);
        let edited = (f32::from(level) + f32::from(u16::MAX) / 64.0 * metres) as u16;
        let raised = TerrainCellEdit {
            cell: [1, 0],
            heights: vec![edited; (side * side) as usize],
            holes: vec![0; hole_words(side)],
        };
        (sim, profile, raised)
    }

    /// Where `actor` stands.
    fn feet(sim: &crate::Simulation, actor: ActorId) -> Vec3 {
        sim.actor(actor).expect("alive").position
    }

    #[test]
    fn live_heights_and_holes_survive_reentry_but_expire_on_departure() {
        for (metres, hole) in [(1.0, false), (-1.0, false), (0.0, true)] {
            let (mut sim, profile, mut edit) = flat_terrain_run(metres);
            if hole {
                edit.holes.fill(!0);
            }
            let cooked = sim.physics().statics_digest();
            let floor = |sim: &crate::Simulation, x| sim.physics().floor_below(Vec3::new(x, 60., 8.), 64.);
            let level = floor(&sim, 24.).unwrap();
            let position = Vec3::new(24., level, 8.);
            let [home, away] = [1, 2].map(|id| {
                let ground = ZoneGround {
                    asset: AssetId::from_bytes([id; 16]),
                    pack: String::new(),
                    digest: cooked,
                    physics: sim.physics().statics_copy(),
                    props: Props::default(),
                    navigation: None,
                    spawners: vec![SimSpawner { id: 1, position, yaw: 0. }],
                    cooked: Vec::new(),
                    zone: None,
                    tables: 0,
                };
                ZoneEntry { zone: sim.add_zone(ground).unwrap(), spawner: 0 }
            });
            let player = sim
                .spawn(crate::ActorSpawn { position, controller: Some(profile), ..Default::default() })
                .unwrap();
            sim.enter_zone(home, player).unwrap();
            sim.edit_terrain(std::slice::from_ref(&edit)).unwrap();
            sim.edit_terrain(&[edit]).unwrap();
            let changed = sim.physics().statics_digest();
            assert_ne!(changed, cooked);
            sim.enter_zone(home, player).unwrap();
            assert_eq!(sim.physics().statics_digest(), changed);
            assert_eq!(floor(&sim, 8.), Some(level));
            if hole {
                assert_eq!(floor(&sim, 24.), None);
            } else {
                assert!((feet(&sim, player).y - level - metres).abs() < 0.01);
            }
            sim.enter_zone(away, player).unwrap();
            assert!(sim.world().resource::<CharacterWorld>().edited.is_empty());
            sim.enter_zone(home, player).unwrap();
            for _ in 0..=30 {
                assert_eq!(sim.physics().statics_digest(), cooked);
                assert_eq!(floor(&sim, 24.), Some(level));
                assert!((feet(&sim, player).y - level).abs() < 0.01);
                sim.step(&crate::TickActions::NEUTRAL);
            }
        }
    }

    /// A crate falls into a hole dug under it (M7 D3b), and is back where it was put, with the ground, once the zone is
    /// left and entered again.
    #[test]
    fn a_prop_goes_with_ground_edited_under_it() {
        use sapphire_physics::Shape;

        let (mut sim, profile, edit) = flat_terrain_run(-1.0);
        let level = sim.physics().floor_below(Vec3::new(24.0, 60.0, 8.0), 64.0).unwrap();
        let start = Vec3::new(20.0, level, 8.0);
        let [home, away] = [1, 2].map(|id| {
            let ground = ZoneGround::bare(id, sim.physics().statics_copy(), start);
            ZoneEntry { zone: sim.add_zone(ground).unwrap(), spawner: 0 }
        });
        let player = sim
            .spawn(crate::ActorSpawn { position: start, controller: Some(profile), ..Default::default() })
            .unwrap();
        sim.enter_zone(home, player).unwrap();
        let shape = Shape::Box { half_extents: Vec3::splat(0.4) };
        let crates = crate::PropDesc::new(shape, Vec3::new(24.0, level + 0.4, 8.0), 60.0);
        sim.add_prop(&crates).unwrap();
        let height = |sim: &crate::Simulation| sim.props()[0].now.position.y - 0.4 - level;
        let settle = |sim: &mut crate::Simulation| {
            for _ in 0..120 {
                sim.step(&crate::TickActions::NEUTRAL);
            }
        };
        settle(&mut sim);
        assert!(height(&sim).abs() < 0.02);
        sim.edit_terrain(&[edit]).unwrap();
        settle(&mut sim);
        assert!((height(&sim) + 1.0).abs() < 0.03, "{}", height(&sim));
        sim.enter_zone(away, player).unwrap();
        assert!(sim.props().is_empty());
        sim.enter_zone(home, player).unwrap();
        settle(&mut sim);
        assert!(height(&sim).abs() < 0.02, "{}", height(&sim));
        assert_eq!(sim.stats().props_lost, 0);
    }

    /// M6 W14d (a fix after its third review): after a raise, everything placed at the cook's height on the cell
    /// stands on the raised ground, through the one placement path: a spawn (a wave's, a restart's cast), a teleport
    /// (a checkpoint's return) and a zone's entry all place there. A raise of 3 m, past any capsule's height, too;
    /// a place on the other cell, which no edit reached, keeps the cook's height, and one under the cooked ground (a
    /// cave) stays where it is.
    #[test]
    fn what_is_placed_on_an_edited_cell_after_the_edit_stands_on_it() {
        use crate::{ActorSpawn, Place};

        let (mut sim, profile, raised) = flat_terrain_run(3.0);
        let ground = |sim: &crate::Simulation, x: f32| {
            sim.physics().floor_below(Vec3::new(x, 60.0, 8.0), 64.0).expect("ground")
        };
        let cooked = ground(&sim, 24.0);
        let spawn = |position| ActorSpawn { position, controller: Some(profile), ..ActorSpawn::default() };
        let before = sim.spawn(spawn(Vec3::new(4.0, cooked, 8.0))).expect("spawns");
        sim.edit_terrain(std::slice::from_ref(&raised)).expect("takes it");
        let new = ground(&sim, 24.0);
        assert!((new - cooked - 3.0).abs() < 0.01, "raised 3 m: {cooked} to {new}");

        let spawned = sim.spawn(spawn(Vec3::new(24.0, cooked, 8.0))).expect("spawns");
        assert_eq!(feet(&sim, spawned).y, new, "a spawn at the cook's height stands on the raise");
        let place = Place { position: Vec3::new(28.0, cooked, 4.0), yaw: 0.0 };
        sim.teleport(before, place).expect("it's alive");
        assert_eq!(feet(&sim, before).y, new, "a teleport to the cook's height stands on the raise");
        let other = Place { position: Vec3::new(8.0, cooked, 4.0), yaw: 0.0 };
        sim.teleport(before, other).expect("it's alive");
        assert_eq!(feet(&sim, before).y, cooked, "the cell no edit reached keeps the cook's height");
        let cave = Place { position: Vec3::new(24.0, cooked - 2.0, 4.0), yaw: 0.0 };
        sim.teleport(before, cave).expect("it's alive");
        assert_eq!(feet(&sim, before).y, cooked - 2.0, "one under the cooked ground stays");
        sim.step(&crate::TickActions::NEUTRAL);
        assert!((feet(&sim, spawned).y - new).abs() < 0.01, "and it stands there: {}", feet(&sim, spawned));
    }

    /// M6 W14d (a fix after its fourth review): a cell edited twice keeps its cooked field from before the
    /// first edit, so a spawn at the cooked height after a 1 m raise and then a 3 m one stands on the 3 m ground;
    /// and a cell dug 3 m stands a spawn at the cooked height on the dug ground, not in the air over it.
    #[test]
    fn a_second_edit_and_a_dig_stand_a_spawn_at_the_cooked_height_on_the_edit() {
        use crate::ActorSpawn;

        let ground = |sim: &crate::Simulation| {
            sim.physics().floor_below(Vec3::new(24.0, 60.0, 8.0), 64.0).expect("ground")
        };
        let (mut sim, profile, once) = flat_terrain_run(1.0);
        let (_, _, thrice) = flat_terrain_run(3.0);
        let cooked = ground(&sim);
        let spawn = |position| ActorSpawn { position, controller: Some(profile), ..ActorSpawn::default() };
        sim.edit_terrain(std::slice::from_ref(&once)).expect("takes it");
        sim.edit_terrain(std::slice::from_ref(&thrice)).expect("takes it");
        let raised = ground(&sim);
        assert!((raised - cooked - 3.0).abs() < 0.01, "{cooked} to {raised}");
        let spawned = sim.spawn(spawn(Vec3::new(24.0, cooked, 8.0))).expect("spawns");
        assert_eq!(feet(&sim, spawned).y, raised, "on the second edit's ground, from the cook's height");

        let (mut sim, profile, dug) = flat_terrain_run(-3.0);
        let spawn = |position| ActorSpawn { position, controller: Some(profile), ..ActorSpawn::default() };
        sim.edit_terrain(std::slice::from_ref(&dug)).expect("takes it");
        let low = ground(&sim);
        assert!((cooked - low - 3.0).abs() < 0.01, "{cooked} to {low}");
        let spawned = sim.spawn(spawn(Vec3::new(24.0, cooked, 8.0))).expect("spawns");
        assert_eq!(feet(&sim, spawned).y, low, "on the dug ground, not in the air over it");
    }

    /// Whoever an edit lifts onto uneven ground stands at the same height, to the bit, when the thread rounds otherwise.
    #[test]
    fn an_edit_on_a_spoiled_thread_lifts_to_the_same_ground() {
        use sapphire_math::float_state::FloatState;

        let lifted = |state: FloatState| {
            let (mut sim, profile, mut raised) = flat_terrain_run(3.0);
            for (index, height) in raised.heights.iter_mut().enumerate() {
                *height += (index * 37 % 101) as u16;
            }
            let level = sim.physics().floor_below(Vec3::new(24.0, 60.0, 8.0), 64.0).expect("ground");
            let stood = [(17.3, 1.7), (22.1, 6.9), (29.7, 13.3)].map(|(x, z)| {
                let position = Vec3::new(x, level, z);
                let spawn = crate::ActorSpawn { position, controller: Some(profile), ..Default::default() };
                sim.spawn(spawn).expect("spawns")
            });
            // SAFETY: an edit takes the default state before it computes anything.
            unsafe { state.spoil_while(|| sim.edit_terrain(&[raised])) }.expect("takes it");
            stood.map(|actor| feet(&sim, actor).y)
        };
        let right = lifted(FloatState::DEFAULT);
        for &(name, state) in FloatState::SPOILED {
            assert_eq!(lifted(state), right, "{name}");
        }
    }

    #[test]
    fn a_lift_only_keeps_a_diver_in_deep_water() {
        use crate::ActorSpawn;
        use sapphire_zone::{ZoneDocument, ZoneGeometry};
        for (level, expected) in [(10.0, TraversalMode::None), (16.0, TraversalMode::Diving)] {
            let (mut sim, profile, raised) = flat_terrain_run(3.0);
            let zone = format!(
                r#"(type:"sapphire::zone::ZoneDocument",version:2,data:(
                grid:(cell_size:32.0),water:[(name:"pool",
                shape:Lake(outline:[(0.0,0.0),(40.0,0.0),(40.0,16.0),(0.0,16.0)],height:{level:?}))]))"#
            );
            let geometry =
                ZoneGeometry { reflections: Some(AssetId::from_bytes([7; 16])), ..Default::default() };
            let bytes = ZoneDocument::from_ron(&zone).unwrap().cook(geometry).unwrap().to_cooked().unwrap();
            sim.set_zone(Zone::read(&bytes).unwrap(), ZoneCast { moves: &[], controller: None }, |_| None)
                .unwrap();
            let diver = sim
                .spawn(ActorSpawn {
                    position: Vec3::new(24.0, 9.0, 8.0),
                    controller: Some(profile),
                    ..ActorSpawn::default()
                })
                .unwrap();
            let entity = sim.world().resource::<ActorTable>().entity(diver).unwrap();
            let world = sim.ecs_mut().world_mut();
            let mut controller = world.get_mut::<CharacterController>(entity).unwrap();
            controller.state.traversal = TraversalMode::Diving;
            controller.state.mode = GroundMode::Airborne;
            sim.edit_terrain(&[raised]).unwrap();
            let state = sim.actor(diver).unwrap().controller.state;
            assert!((feet(&sim, diver).y - 11.0).abs() < 0.01);
            assert_eq!(state.traversal, expected);
            assert_eq!(state.mode == GroundMode::Grounded, expected == TraversalMode::None);
        }
    }

    /// M6 W14d (a fix after its third review): a glider the raise swallowed is lifted onto it with its glide ended, as
    /// a landing ends it, not left gliding on the ground.
    #[test]
    fn a_lift_ends_a_glide() {
        use crate::{ActorSpawn, TraversalMode};

        let (mut sim, profile, raised) = flat_terrain_run(3.0);
        let spawn = ActorSpawn {
            position: Vec3::new(24.0, 9.0, 8.0),
            controller: Some(profile),
            ..ActorSpawn::default()
        };
        let glider = sim.spawn(spawn).expect("spawns");
        let entity = sim.world().resource::<ActorTable>().entity(glider).expect("alive");
        let world = sim.ecs_mut().world_mut();
        let mut controller = world.get_mut::<CharacterController>(entity).expect("a controller");
        controller.state.traversal = TraversalMode::Gliding;
        controller.state.mode = GroundMode::Airborne;
        sim.edit_terrain(std::slice::from_ref(&raised)).expect("takes it");
        let state = sim.world().get::<CharacterController>(entity).expect("a controller").state;
        assert!((feet(&sim, glider).y - 11.0).abs() < 0.01, "lifted: {}", feet(&sim, glider));
        assert_eq!((state.traversal, state.mode), (TraversalMode::None, GroundMode::Grounded));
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
