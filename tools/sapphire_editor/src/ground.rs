//! The ground a zone's objects are snapped to (M6 T9b): its colliders, as the editor has their document now
//! (edits not saved included, so what's seen is what's met), cooked as a cook would and queried by the physics'
//! own ray. What the ray sees is every collider of the zone's authored document but those the object itself names:
//! a placement standing in its own collider would otherwise land on its own roof. A snap never reads the cooked
//! pack, which can be older than the document. A wall stroke (M6 G10) does: [`Ground::from_cooked`] is the zone's
//! last cook's colliders, with that cook's terrain (M6 G11), so its faces miss unsaved edits of either.
//!
//! [`Ground::below`] is what [`crate::commands::Command::SnapToGround`] drops an object by; [`Ground::meet`] is
//! where a ray first meets it, and on which face, for a drag from the browser to place at (T10).
//!
//! **A zone's terrain is ground too** (M6 T13b): its heights as [`Heights`] holds them, the field a cook of the
//! terrain document's tiles makes ([`CookedTerrainField`], by the function the zone's cook writes its simulation
//! half with, `field_cell`), read from the tiles as the editor has them now, never from the cooked field: the two
//! agree once a cook has taken the files as they are. A ray meets whichever of the colliders and the terrain it
//! meets first; one that starts under the terrain's surface is inside it, as one that starts inside a collider is,
//! so a point sunk more than [`LIFT`] under the surface is never lifted by a snap. The terrain has no underside to
//! meet, and over a hole a ray passes down through it, straight or aslant, meeting nothing of the terrain's (a
//! placing there is refused). A drop or a snap on the terrain stands on its surface at the height
//! [`CookedTerrainField::height_at`] gives there, the height the simulation stands a body on.
//!
//! Only colliders in [`Group::World`] are ground, as [`PhysicsWorld::floor_below`] has it: a camera's or a
//! character's blocker (an arena's unseen walls) is passed through. A snap of several objects cooks the colliders
//! once for each, leaving out that one's own, so each lands on the others where they stood before the snap: two
//! crates stacked and snapped together leave the top one where the lower one's top was.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use sapphire_assets::AssetId;
use sapphire_colliders::ColliderDocument;
use sapphire_document::DocumentSet;
use sapphire_math::Vec3;
use sapphire_physics::{Group, GroupMask, PhysicsWorld, QueryFilter};
use sapphire_zone::foliage::wall::{Face, FacePoint};
use sapphire_zone::grid::CellCoord;
use sapphire_zone::terrain::{
    CookedFieldCell, CookedTerrainField, SPACING, TerrainDocument, TileFile, field_cell,
};

use crate::audio::Stamp;
use crate::gizmo::Ray;

/// How far over an object a ray for the ground under it starts, in metres: one sunk this far still lands on top,
/// and nothing hanging over it further up is met.
pub const LIFT: f32 = 0.05;

/// How far a ray for the ground reaches, in metres.
pub const REACH: f32 = 10_000.0;

/// Where a ray meets the ground: [`Ground::meet`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Meeting {
    /// It meets no collider within [`REACH`].
    Nothing,
    /// It starts inside a collider.
    Inside,
    /// It first meets one at `point`, on a face whose outward normal is `normal`.
    At { point: Vec3, normal: Vec3 },
}

/// A zone's colliders and its terrain, for rays (see the [module docs](self)).
pub struct Ground {
    /// None for a zone with no colliders left to meet.
    world: Option<PhysicsWorld>,
    /// The terrain's heights, for a zone with a terrain (M6 T13b).
    terrain: Option<Arc<CookedTerrainField>>,
}

impl std::fmt::Debug for Ground {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Ground")
            .field("colliders", &self.world.is_some())
            .field("terrain", &self.terrain.is_some())
            .finish()
    }
}

impl Ground {
    /// The colliders of `document` but those named in `leaving_out`, or why they don't cook.
    pub fn of(document: &ColliderDocument, leaving_out: &[String]) -> Result<Self, String> {
        let colliders: Vec<_> =
            (document.colliders.iter()).filter(|entry| !leaving_out.contains(&entry.name)).cloned().collect();
        if colliders.is_empty() {
            return Ok(Self::none());
        }
        let set = ColliderDocument { colliders }.cook().map_err(|error| error.to_string())?;
        let bytes = set.to_cooked().map_err(|error| error.to_string())?;
        let archived = sapphire_physics::ColliderSet::read(&bytes).map_err(|error| error.to_string())?;
        let world = PhysicsWorld::from_cooked(archived, 0).map_err(|error| error.to_string())?;
        Ok(Self { world: Some(world), terrain: None })
    }

    /// No colliders, and no terrain until [`Self::on_terrain`] gives it one.
    #[must_use]
    pub const fn none() -> Self {
        Self { world: None, terrain: None }
    }

    /// The same ground with a terrain's heights in it too (M6 T13b), or none with `None`.
    #[must_use]
    pub fn on_terrain(self, terrain: Option<Arc<CookedTerrainField>>) -> Self {
        Self { terrain, ..self }
    }

    /// Whether its terrain has a cell at world `(x, z)`, a hole's square included: where the ground is the
    /// terrain's, not the zone's level (y = 0).
    #[must_use]
    pub fn covers(&self, x: f32, z: f32) -> bool {
        self.terrain.as_deref().is_some_and(|field| covers(field, x, z))
    }

    /// The colliders of a cooked collider set (`bytes`, a zone's as its cook holds them): what a wall stroke
    /// (M6 G10) hangs vines on.
    pub fn from_cooked(bytes: &[u8]) -> Result<Self, String> {
        let archived = sapphire_physics::ColliderSet::read(bytes).map_err(|error| error.to_string())?;
        let world = PhysicsWorld::from_cooked(archived, 0).map_err(|error| error.to_string())?;
        Ok(Self { world: Some(world), terrain: None })
    }

    /// Where `ray` first meets the ground, within [`REACH`]: a ray that starts inside a collider, or under the
    /// terrain's surface, meets it where it starts, which is told apart from a hit.
    #[must_use]
    pub fn meet(&self, ray: Ray) -> Meeting {
        let colliders = self.world.as_ref().map_or(Meeting::Nothing, |world| {
            let ground = QueryFilter::new(Group::World.mask()).excluding_groups(GroupMask::ALL);
            match world.cast_ray(ray.origin, ray.direction, REACH, &ground) {
                None => Meeting::Nothing,
                Some(hit) if hit.distance <= 0.0 => Meeting::Inside,
                Some(hit) => Meeting::At { point: hit.point, normal: hit.normal },
            }
        });
        let terrain =
            self.terrain.as_deref().map_or(Meeting::Nothing, |field| meet_terrain(field, ray, None));
        match (colliders, terrain) {
            (Meeting::Inside, _) | (_, Meeting::Inside) => Meeting::Inside,
            (Meeting::Nothing, other) | (other, Meeting::Nothing) => other,
            (Meeting::At { point: first, .. }, Meeting::At { point: second, .. }) => {
                if (first - ray.origin).length() <= (second - ray.origin).length() {
                    colliders
                } else {
                    terrain
                }
            }
        }
    }

    /// The top of the first collider under `point`, looking down from [`LIFT`] over it. None where that's inside
    /// a collider: what's sunk deeper is the person's to lift, never a snap's.
    #[must_use]
    pub fn below(&self, point: Vec3) -> Option<Vec3> {
        match self.under(point) {
            Meeting::At { point, .. } => Some(point),
            Meeting::Nothing | Meeting::Inside => None,
        }
    }

    /// What [`Self::below`] finds under `point`, telling a point inside a collider apart from one over nothing.
    #[must_use]
    pub fn under(&self, point: Vec3) -> Meeting {
        self.meet(Ray { origin: point + Vec3::Y * LIFT, direction: Vec3::NEG_Y })
    }
}

/// What a wall stroke hangs vines on (M6 G10): the first collider or terrain face its cast meets.
impl Face for Ground {
    fn cast(&self, from: [f32; 3], along: [f32; 3], reach: f32) -> Option<FacePoint> {
        let origin = Vec3::from(from);
        let direction = Vec3::from(along).normalize_or_zero();
        match self.meet(Ray { origin, direction }) {
            Meeting::At { point, normal } if point.distance(origin) <= reach => {
                Some(FacePoint { position: point.to_array(), normal: normal.to_array() })
            }
            Meeting::At { .. } | Meeting::Nothing | Meeting::Inside => None,
        }
    }
}

/// How far a ray steps along over the terrain between looks, in metres: a quarter of the samples' spacing, so a
/// ray grazing a ridge one sample wide still sees it.
const MARCH: f32 = 0.25 * SPACING;

/// Whether `field` holds a cell at world `(x, z)`.
fn covers(field: &CookedTerrainField, x: f32, z: f32) -> bool {
    let size = (field.side - 1) as f32 * field.spacing;
    let (cx, cz) = ((x / size).floor(), (z / size).floor());
    let fits = |value: f32| value.is_finite() && value >= i32::MIN as f32 && value < i32::MAX as f32;
    if !(fits(cx) && fits(cz)) {
        return false;
    }
    let key = [cx as i32, cz as i32];
    field.cells.binary_search_by_key(&key, |cell| cell.coord).is_ok()
}

/// Smallest and largest sample of a tile, in the field's encoded units.
fn extrema(cell: &CookedFieldCell) -> (u16, u16) {
    cell.heights.iter().fold((u16::MAX, 0), |(low, high), &y| (low.min(y), high.max(y)))
}

/// The box `field`'s ground lies within: its cells' corners in X and Z, and the heights its samples hold in Y. None
/// for a field with no cells.
fn bounds(field: &CookedTerrainField, ranges: impl Iterator<Item = (u16, u16)>) -> Option<(Vec3, Vec3)> {
    let size = (field.side - 1) as f32 * field.spacing;
    let (mut low, mut high) = (u16::MAX, 0);
    let (mut least, mut most) = ([i32::MAX; 2], [i32::MIN; 2]);
    for (cell, (min, max)) in field.cells.iter().zip(ranges) {
        (low, high) = (low.min(min), high.max(max));
        for axis in 0..2 {
            (least[axis], most[axis]) = (least[axis].min(cell.coord[axis]), most[axis].max(cell.coord[axis]));
        }
    }
    if field.cells.is_empty() {
        return None;
    }
    let metres = |value| sapphire_zone::terrain::metres(value, field.height_min, field.height_max);
    Some((
        Vec3::new(least[0] as f32 * size, metres(low), least[1] as f32 * size),
        Vec3::new((most[0] + 1) as f32 * size, metres(high), (most[1] + 1) as f32 * size),
    ))
}

/// Where `ray` first meets `field`'s surface from above (see the [module docs](self)), within [`REACH`]: stepped
/// along by [`MARCH`] through the box the ground lies in, the crossing found by halves, and the point put on the
/// surface at its x and z. A ray straight down meets it at the height under its origin exactly.
fn meet_terrain(field: &CookedTerrainField, ray: Ray, cached: Option<(Vec3, Vec3)>) -> Meeting {
    let above = |point: Vec3| field.height_at(point.x, point.z).map(|height| point.y - height);
    let start = above(ray.origin);
    if start.is_some_and(|over| over < 0.0) {
        return Meeting::Inside;
    }
    let at = |point: Vec3| {
        let Some(height) = field.height_at(point.x, point.z) else { return Meeting::Nothing };
        Meeting::At { point: Vec3::new(point.x, height, point.z), normal: normal_at(field, point.x, point.z) }
    };
    if ray.direction.x == 0.0 && ray.direction.z == 0.0 {
        return if ray.direction.y < 0.0 && start.is_some_and(|distance| distance <= REACH) {
            at(ray.origin)
        } else {
            Meeting::Nothing
        };
    }
    let Some((low, high)) = cached.or_else(|| bounds(field, field.cells.iter().map(extrema))) else {
        return Meeting::Nothing;
    };
    // The stretch of the ray inside the box, slab by slab.
    let (mut enter, mut leave) = (0.0_f32, REACH);
    for axis in 0..3 {
        let (origin, direction) = (ray.origin[axis], ray.direction[axis]);
        if direction.abs() < f32::EPSILON {
            if origin < low[axis] || origin > high[axis] {
                return Meeting::Nothing;
            }
            continue;
        }
        let (a, b) = ((low[axis] - origin) / direction, (high[axis] - origin) / direction);
        enter = enter.max(a.min(b));
        leave = leave.min(a.max(b));
    }
    // Preserve a hit on a flat field when clipping to its bottom face. Reconstructing that
    // face from the rounded travel distance can put the last sample slightly above the field.
    let bottom = (low.y - ray.origin.y) / ray.direction.y;
    let point = |along: f32| {
        let mut position = ray.origin + ray.direction * along;
        if ray.direction.y < 0.0 && along == bottom {
            position.y = low.y;
        }
        position
    };
    let under = |along: f32| above(point(along)).is_some_and(|over| over <= 0.0);
    let (mut before, mut along) = (enter, enter);
    while along <= leave {
        if under(along) {
            // Over the surface (or a hole, or off the terrain) at `before`, under it at `along`.
            let (mut over, mut beneath) = (before, along);
            for _ in 0..24 {
                let middle = 0.5 * (over + beneath);
                if under(middle) {
                    beneath = middle;
                } else {
                    over = middle;
                }
            }
            // Down a hole and into its side: the ray meets no ground of the terrain's, as one straight down a
            // hole doesn't.
            let last = point(over);
            if above(last).is_none() && covers(field, last.x, last.z) {
                return Meeting::Nothing;
            }
            return at(point(beneath));
        }
        if along == leave {
            break;
        }
        before = along;
        along = (along + MARCH).min(leave);
    }
    Meeting::Nothing
}

/// The surface's upward normal at world `(x, z)`, from its heights a little to either side.
fn normal_at(field: &CookedTerrainField, x: f32, z: f32) -> Vec3 {
    let step = 0.05 * field.spacing;
    let height = |dx: f32, dz: f32| field.height_at(x + dx, z + dz);
    let centre = height(0.0, 0.0).unwrap_or(0.0);
    let slope = |less: Option<f32>, more: Option<f32>| {
        let across = if less.is_some() && more.is_some() { 2.0 * step } else { step };
        (more.unwrap_or(centre) - less.unwrap_or(centre)) / across
    };
    let along_x = slope(height(-step, 0.0), height(step, 0.0));
    let along_z = slope(height(0.0, -step), height(0.0, step));
    Vec3::new(-along_x, 1.0, -along_z).normalize_or(Vec3::Y)
}

#[derive(Debug)]
struct HeightTile {
    id: AssetId,
    read: ReadAt,
    /// Whether its file has changed since it was read from it ([`Heights::look_at_files`]).
    moved: bool,
    extrema: (u16, u16),
}

/// What a tile was read from, as it was then.
#[derive(Debug)]
enum ReadAt {
    /// Its open document, at this revision.
    Open(u64),
    File(PathBuf, Option<Stamp>),
}

impl ReadAt {
    const fn revision(&self) -> Option<u64> {
        match self {
            Self::Open(revision) => Some(*revision),
            Self::File(..) => None,
        }
    }
}

/// A terrain's heights as the editor has them (M6 T13b, see the [module docs](self)): the field a cook makes of
/// its tiles, each tile as its open document holds it or, while it isn't open, as its file is, read again a cell at
/// a time as its tile's document or file changes. The brush's disc and its dabs, placing and the snap read it.
#[derive(Debug, Default)]
pub struct Heights {
    /// The terrain document, and the revision of it the cells were laid out by.
    terrain: Option<(AssetId, u64)>,
    /// Each cell's tile, in the field's order, and what it was read from.
    tiles: Vec<HeightTile>,
    bounds: Option<(Vec3, Vec3)>,
    field: Option<Arc<CookedTerrainField>>,
    /// Cells read from their tiles since it was made, counted: a stroke's dab reads again only what it wrote.
    cells_read: u64,
}

impl Heights {
    /// The heights of terrain document `terrain` as `documents` hold it now, read again where its tiles changed since
    /// the last look; or why there are none: a terrain that isn't open or doesn't read, names no tiles yet, or names
    /// one that doesn't read.
    pub fn follow(
        &mut self,
        documents: &DocumentSet,
        terrain: AssetId,
    ) -> Result<Arc<CookedTerrainField>, String> {
        let document = documents.get::<TerrainDocument>(terrain).ok_or("the terrain document isn't open")?;
        let revision = document.revision();
        if self.terrain != Some((terrain, revision)) {
            self.terrain = None;
            self.tiles.clear();
            self.bounds = None;
            self.field = None;
            let read = document.value().ok_or("the terrain document doesn't read now")?;
            let named = read.tiles_by_cell();
            let (mut cells, mut tiles, mut side) = (Vec::with_capacity(named.len()), Vec::new(), None);
            for (cell, tile) in named {
                let ((made, its_side), at) = read_tile(documents, cell, tile)?;
                self.cells_read += 1;
                if *side.get_or_insert(its_side) != its_side {
                    return Err(format!(
                        "cell ({}, {})'s tile is another size than the others",
                        cell.x, cell.z
                    ));
                }
                tiles.push(HeightTile { id: tile, read: at, moved: false, extrema: extrema(&made) });
                cells.push(made);
            }
            let side = side.ok_or("the terrain names no tiles yet")?;
            let field = CookedTerrainField {
                spacing: SPACING,
                side,
                height_min: read.heights.min,
                height_max: read.heights.max,
                cells,
            };
            self.tiles = tiles;
            self.field = Some(Arc::new(field));
            self.terrain = Some((terrain, revision));
        }
        let field = self.field.as_mut().ok_or("the terrain's heights didn't read")?;
        for (index, tile) in self.tiles.iter_mut().enumerate() {
            let now = documents.binary(tile.id).map(sapphire_document::binary::BinaryDocument::revision);
            if now == tile.read.revision() && !tile.moved {
                continue;
            }
            let [x, z] = field.cells[index].coord;
            let ((made, side), read_at) = read_tile(documents, CellCoord { x, z }, tile.id)?;
            if side != field.side {
                // They may all be another size by now: laid out again, which says so if they aren't.
                self.terrain = None;
                return self.follow(documents, terrain);
            }
            self.bounds = None;
            tile.extrema = extrema(&made);
            Arc::make_mut(field).cells[index] = made;
            (tile.read, tile.moved) = (read_at, false);
            self.cells_read += 1;
        }
        if self.bounds.is_none() {
            self.bounds = bounds(field, self.tiles.iter().map(|tile| tile.extrema));
        }
        Ok(Arc::clone(field))
    }

    /// Looks at the files of the tiles read from them: one that has changed is read again when next followed.
    pub(crate) fn look_at_files(&mut self) {
        for tile in &mut self.tiles {
            if let ReadAt::File(path, stamp) = &tile.read {
                tile.moved |= Stamp::of(path) != *stamp;
            }
        }
    }

    /// Cast a brush ray using the bounds of the same revision the disc will draw on.
    pub fn cast(
        &mut self,
        documents: &DocumentSet,
        terrain: AssetId,
        ray: Ray,
    ) -> Result<(Arc<CookedTerrainField>, Meeting), String> {
        let field = self.follow(documents, terrain)?;
        let meeting = meet_terrain(&field, ray, self.bounds);
        Ok((field, meeting))
    }

    /// How many cells it has read from their tiles since it was made.
    #[must_use]
    pub const fn cells_read(&self) -> u64 {
        self.cells_read
    }
}

/// Cell `cell`'s heights and holes from tile `tile`, its open document's bytes or else its file's, with the tile's
/// side, and the revision of the document it read (`None`: the file).
fn read_tile(
    documents: &DocumentSet,
    cell: CellCoord,
    tile: AssetId,
) -> Result<((CookedFieldCell, u32), ReadAt), String> {
    let (bytes, at) = match documents.binary(tile) {
        Some(open) => (Cow::Borrowed(open.bytes()), ReadAt::Open(open.revision())),
        None => {
            let path = documents
                .sidecars()
                .source_of(tile)
                .ok_or_else(|| format!("the tile {tile} isn't under the editor's roots"))?;
            // Before it's read: a change between the two is read twice rather than missed.
            let stamp = Stamp::of(&path);
            let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            (Cow::Owned(bytes), ReadAt::File(path, stamp))
        }
    };
    let read =
        TileFile::read(&bytes).map_err(|error| format!("cell ({}, {})'s tile: {error}", cell.x, cell.z))?;
    Ok(((field_cell(cell, &read), read.side), at))
}

#[cfg(test)]
mod tests {
    use sapphire_colliders::{ColliderEntry, ColliderShape, Group, Rotation};

    use super::*;

    fn slab(name: &str, top: f32) -> ColliderEntry {
        ColliderEntry {
            name: name.to_owned(),
            shape: ColliderShape::Box { half_extents: [4.0, 0.5, 4.0] },
            position: [0.0, top - 0.5, 0.0],
            rotation: Rotation::None,
            groups: vec![Group::World],
        }
    }

    #[test]
    fn terrain_hits_stop_at_the_ray_reach() {
        let field = CookedTerrainField {
            spacing: 1.0,
            side: 21,
            height_min: 0.0,
            height_max: 10.0,
            cells: vec![CookedFieldCell { coord: [0, 0], heights: vec![0; 441], holes: vec![0; 13] }],
        };
        let ground = Ground::none().on_terrain(Some(Arc::new(field)));
        for x in [0.0, 0.0001] {
            let cast = |height| {
                ground.meet(Ray {
                    origin: Vec3::new(5.0, height, 5.0),
                    direction: Vec3::new(x, -1.0, 0.0).normalize(),
                })
            };
            assert!(matches!(cast(REACH - 1.0), Meeting::At { .. }));
            assert_eq!(cast(REACH + 0.01), Meeting::Nothing);
        }
    }

    /// The ground under a point is the top of what's below it, leaving out what's left out: never what hangs over
    /// it, nor a blocker, nor one it starts inside.
    /// A wall stroke's casts meet a terrain's cliff as they meet a collider's wall (M6 G11): vines half way up its
    /// face, turned out of it, and none on the flat ground at its foot.
    #[test]
    fn a_wall_stroke_meets_a_terrains_cliff() {
        use sapphire_zone::foliage::wall::{WallBrush, hangs_on, paint};
        let side: u32 = 21;
        let heights = (0..side * side).map(|index| if index % side > 10 { 60_000 } else { 0 }).collect();
        let holes = vec![0; ((side - 1) * (side - 1)).div_ceil(32) as usize];
        let cells = vec![CookedFieldCell { coord: [0, 0], heights, holes }];
        let field = CookedTerrainField { spacing: 1.0, side, height_min: 0.0, height_max: 6.553_5, cells };
        let ground = Ground::none().on_terrain(Some(Arc::new(field)));
        let brush =
            WallBrush { from: [9.0, 3.0, 2.5], to: [9.0, 3.0, 17.5], toward: [1.0, 0.0, 0.0], spacing: 1.0 };
        let vines = paint(&ground, &brush).expect("paints");
        assert_eq!(vines.len(), 16);
        for vine in &vines {
            let [x, y, _] = vine.position;
            assert!((x - 10.5).abs() < 0.02 && (y - 3.0).abs() < 0.1, "on the face: {vine:?}");
            assert_eq!(vine.yaw, 192, "out of it, toward -X");
            assert!(hangs_on(&ground, vine));
        }
        let down = WallBrush { to: [9.0, 3.0, 9.0], toward: [0.0, -1.0, 0.0], ..brush };
        assert!(paint(&ground, &down).expect("paints").is_empty(), "flat ground takes none");
    }

    #[test]
    fn the_ground_is_the_first_top_below() {
        let blocker = ColliderEntry {
            groups: vec![Group::CameraBlocker, Group::CharacterBlocker],
            ..slab("wall", 2.0)
        };
        let document = ColliderDocument { colliders: vec![slab("floor", 0.25), slab("roof", 5.0), blocker] };
        let ground = Ground::of(&document, &[]).expect("cooks");
        let under = |ground: &Ground, y: f32| ground.below(Vec3::new(1.0, y, 1.0)).map(|hit| hit.y);
        assert!((under(&ground, 5.02).expect("the roof's top, just under") - 5.0).abs() < 1e-5);
        assert!((under(&ground, 3.0).expect("under the roof, through the blocker") - 0.25).abs() < 1e-5);
        assert!((under(&ground, 0.7).expect("the floor") - 0.25).abs() < 1e-5);
        assert!((under(&ground, 0.22).expect("sunk within the lift") - 0.25).abs() < 1e-5);
        assert_eq!(under(&ground, 0.0), None, "sunk deeper: inside the floor, so no hit at 0");
        let roofless = Ground::of(&document, &["roof".to_owned()]).expect("cooks");
        assert!((under(&roofless, 5.5).expect("the floor") - 0.25).abs() < 1e-5);
        let none =
            Ground::of(&document, &["roof".to_owned(), "floor".to_owned()]).expect("cooks the blocker");
        assert_eq!(under(&none, 2.0), None, "a blocker is no ground");
    }
}
