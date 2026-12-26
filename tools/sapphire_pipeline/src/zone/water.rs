//! A zone's drawn water (M6 W3a): each lake's and river's surface, its mesh and its info texture, cooked with the
//! zone into a `.swater` of its own (`town.water.<id>.swater`), which the `.szone` names outside its digest.
//! [`sapphire_zone::water::drawn`] says what a mesh and an info texture hold; this module makes them.
//!
//! # Per body
//!
//! A body is one asset whatever cells it spans, as it's one draw: a lake's outline and a river's ribbon are
//! single shapes the renderer culls by their bounds, an info texture is read across the whole of one with no
//! seam, and a zone holds at most sixteen. The sea has no mesh: its grid follows the camera (H1b).
//!
//! # The sea's coast (M6 H2)
//!
//! The sea's `.swater` holds its coast's info texture alone ([`cook_sea`]), a lake's channels over a band of the
//! ground: where its bed lies under its surface shallower than [`SEA_BAND_DEPTH`], or its water meets land (a cliff's
//! foot), found on a scan [`SEA_SCAN`] of its texels apart over the ground's extent (the colliders' and the terrain's;
//! a point with no floor, off the ground or over a hole, is neither water nor land, so the ground's own edges are no
//! coast), grown by [`SEA_BAND_MARGIN`] each way and a texel past that, which is land ([`INLAND`]) where the texel in
//! from it is land and open sea ([`OPEN_SEA`]) elsewhere, so a read across its edge never reads water under the sand;
//! outside it the grid and the twin read its nearest edge texel (the sea rests under the land past it) and the pixels
//! read open sea on every side. Its texel is [`texel`], doubled until neither side passes [`MAX_INFO_SIDE`] and it fits
//! the room the zone's lakes and rivers leave of [`info_budget`] ([`sea_room`]); a sea with no shallows, no ground or
//! no room holds one texel of open sea, which the renderer reads as H1b's.
//!
//! Its bed is the document's `World` colliders ([`ColliderGround`]), not the set G1b joins its trunks into: a
//! tree that a foliage rule stands in a lake, one that doesn't keep off water, reads as water, with no shore
//! round it; and, in a zone with terrain, the terrain's field ([`WaterGround`], M6 W13a): the highest of a
//! collider face and the field's ground under the surface is the bed, a face above it or the field's ground
//! standing over the surface is land. A body's key holds the field's heights and holes then, so a sculpt
//! recooks it. A zone without terrain cooks every body as before, byte for byte.
//!
//! # Sizes
//!
//! Each cook has its own (the desktop cook's for Desktop-High and Desktop-Low, the mobile cook's for the phones):
//!
//! - **The mesh's square** is [`spacing`] (2 m, 4 m on mobile), doubled until the body has at most
//!   [`MAX_QUADS`] of them: a lake's squares over its drawn bounds, a river's sections times its columns; then,
//!   while the zone's meshes come to more than [`mesh_budget`] (12 MiB, 3 MiB on mobile) at [`QUAD_BYTES`] a
//!   square, the body with the most squares (the first of them on a tie) doubles its own.
//! - **The info texture's texel** is [`texel`] (1 m, 2 m on mobile), doubled until neither side passes
//!   [`MAX_INFO_SIDE`] texels; then, while the zone's info textures together pass [`info_budget`] (spec §3.4's
//!   4 MiB, 1 MiB on mobile), the body with the most texels (the first of them on a tie) doubles its own. So a
//!   body's sizes are the zone's shapes' to say, before anything cooks, and each body keys alone.
//!
//! # Determinism
//!
//! Every byte comes from `f64` sums, products, quotients and square roots of `f32` values (each correctly
//! rounded), comparisons, `floor` and `round`, and integer arithmetic: a grown outline's corners and the
//! ribbon's frames are those sums and roots; the triangulation and the grid's cut decide on orientations of
//! `f32` points, which `f64` computes exactly; the bed is [`ColliderGround`]'s sums and products and the
//! terrain field's own exact height (`CookedTerrainField::height_at`); the shore (M6 H8a) is found by halving between
//! two texels, and its distance is the least over its pieces, whatever their order, and one root; the current beside
//! it comes by an exact integer distance transform (Meijster, Roerdink and Hesselink's). No
//! transcendental, no hash order, no thread count: the same bytes on every machine.
//!
//! # Refusals
//!
//! A body the cook can't draw fails the zone's cook by its field: a lake whose outline grown by its margin
//! meets itself (`water[i].shore_margin`), a river that turns back on itself or turns so tightly for its width
//! that its inner bank folds over its stretch (`water[i].shape.points[j]`).

use std::collections::BTreeMap;

use sapphire_colliders::document::MIN_TRIANGLE_AREA;
use sapphire_zone::terrain::CookedTerrainField;
use sapphire_zone::water::check_outline_points;
use sapphire_zone::water::drawn::{
    self, INLAND, InfoTexture, MAX_DEPTH, MAX_INFO_SIDE, OPEN_SEA, REACH, SEA_BAND_DEPTH, WaterMesh,
    WaterVertex,
};
use sapphire_zone::water::ice::river_ice;
use sapphire_zone::water::river::stretch_falls;
use sapphire_zone::{RiverPoint, WaterBody, WaterKind, WaterShape};
use serde::Serialize;

use super::ZoneCookError;
use super::scatter::ColliderGround;
use crate::cache::Stage;
use crate::cook::Cook;

/// The `.swater` writer. Bump the version whenever it changes output for the same body, sizes and colliders.
/// 2: M6 H2, the sea's coast. 3: M6 H8a, the info texture in metres, its shore between its texels. 5: M6 H8b, a fall's
/// sheet curving past its lip, cut finely (4 was its unlanded first draft's). 6: M6 Z3 (H8b's owed), a turned lip's
/// sheet leaving along the reach above. 7: frozen rivers use the walkable sheet. 8: a lake's corners in line across its
/// water stay corners of the triangles either side.
pub const WATER_COOKER: Stage = Stage { name: "swater", version: 8 };

/// What a texel of an info texture costs, in bytes: four half floats.
pub const TEXEL_BYTES: u64 = size_of::<drawn::InfoTexel>() as u64;

/// How many times the cook halves the way between a texel's centre in the water and its neighbour's on land to find
/// where the water ends (M6 H8a): a 1024th of a texel.
const SHORE_HALVINGS: u32 = 10;

/// How far the sea's band reaches past its shallows each way, in metres (M6 H2): past the swash's run up the
/// sand (8 m, `sapphire_look::water::SWASH_LANDWARD`) and the foam line along it.
pub const SEA_BAND_MARGIN: f64 = 12.0;

/// How many of its cook's texels apart the sea's shallows are found (M6 H2).
pub const SEA_SCAN: f32 = 4.0;

/// The coarsest texel the sea's band may take, in metres: past it, the sea holds one texel of open sea.
const SEA_MAX_TEXEL: f32 = 64.0;

/// The most squares a body's mesh is cut into (see the [module docs](self#sizes)).
pub const MAX_QUADS: u64 = 1 << 16;

/// How far either side of a river's fall its sections stand a fall's step apart, metres across the ground (M6 H8b).
pub const FALL_REACH: f64 = 2.0;

/// A fall's sections' least and most spacing along the water, metres (M6 H8b): an eighth of the river's square,
/// within these.
pub const FALL_STEP: [f64; 2] = [0.25, 0.5];

/// How far a fall's sheet is thrown out in front of its straight line at most, metres (M6 H8b), and that as a share of
/// the line's length: under [`FALL_STRAY`].
const FALL_THROW: f64 = 0.25;
const FALL_THROW_SHARE: f64 = 0.06;

/// The farthest a fall's drawn sheet stands from the river's own points, which the simulation reads, metres
/// (M6 H8b): a body at the lip stands this near the drawn curve at worst.
pub const FALL_STRAY: f64 = 0.3;

/// How far a fall's inner points may stand off the line from its lip to its foot for its sheet to curve, metres.
const FALL_ON_LINE: f64 = 0.01;

/// How far sideways a fall's sheet must be thrown at the most for its lip to count as turned in plan, metres: a turn
/// too small to throw it a millimetre aside (a river whose points round to a hair off one line) runs straight on.
const FALL_ASIDE: f64 = 0.001;

/// How far a lake's grown outline mitres a corner before it bevels it, as a share of its margin.
const MITRE_LIMIT: f64 = 2.0;

/// The mesh's square on `cook`, before a large body doubles it, in metres.
pub const fn spacing(cook: Cook) -> f32 {
    match cook {
        Cook::Desktop => 2.0,
        Cook::Mobile => 4.0,
    }
}

/// The info texture's texel on `cook`, before a large body or a full zone doubles it, in metres.
pub const fn texel(cook: Cook) -> f32 {
    match cook {
        Cook::Desktop => 1.0,
        Cook::Mobile => 2.0,
    }
}

/// What a zone's info textures may hold together on `cook`, in bytes (spec §3.4).
pub const fn info_budget(cook: Cook) -> u64 {
    match cook {
        Cook::Desktop => 4 << 20,
        Cook::Mobile => 1 << 20,
    }
}

/// What a zone's meshes may hold together on `cook`, in bytes, as [`QUAD_BYTES`] counts them: with
/// [`info_budget`], the asset server's budget for water meshes.
pub const fn mesh_budget(cook: Cook) -> u64 {
    match cook {
        Cook::Desktop => 12 << 20,
        Cook::Mobile => 3 << 20,
    }
}

/// What a square of a mesh costs, as [`sizes`] counts it: a vertex of 20 bytes and two triangles of 12. A cut
/// square's extra pieces are on top, which the budgets' rounding leaves room for.
pub const QUAD_BYTES: u64 = 20 + 2 * 12;

/// What a body is cooked at: its mesh's square and its info texture's texel, in metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Sizes {
    pub spacing: f32,
    pub texel: f32,
}

/// What keys a body's drawn surface in place of the zone's document: its ID (the surface holds it, so a renamed
/// body, or another of the same outline, never takes a cached surface naming the wrong one), its shape, its
/// margin, the `sizes` the zone's water gives it and the colliders' triangulation ([`crate::nav::TRIANGULATION`]),
/// as its bed lies on their triangles; the colliders' key is its dependency. In a zone with terrain, `terrain`
/// is what the bed reads of it, its heights and holes (`TerrainPlan::bed_recipe`); a zone without keys as it did
/// before terrain could be a bed.
pub fn recipe(body: &WaterBody, sizes: Option<Sizes>, terrain: Option<blake3::Hash>) -> blake3::Hash {
    recipe_on(body, sizes, crate::nav::TRIANGULATION, terrain)
}

/// [`recipe`] on the colliders' triangulation of version `triangulation`.
fn recipe_on(
    body: &WaterBody,
    sizes: Option<Sizes>,
    triangulation: u32,
    terrain: Option<blake3::Hash>,
) -> blake3::Hash {
    let id = sapphire_core::Name::new(&body.name).as_u64();
    let encoded = match terrain {
        None => sapphire_serialize::postcard::to_allocvec(&(
            id,
            &body.shape,
            frozen_river(body),
            body.shore_margin,
            sizes,
            triangulation,
        )),
        Some(terrain) => sapphire_serialize::postcard::to_allocvec(&(
            id,
            &body.shape,
            frozen_river(body),
            body.shore_margin,
            sizes,
            triangulation,
            terrain.as_bytes(),
        )),
    };
    blake3::hash(&encoded.expect("a water recipe always encodes"))
}

/// What a body's bed lies on (see the [module docs](self#per-body)): the zone's `World` colliders and its
/// terrain's field, either, both or neither.
#[derive(Clone, Copy, Default)]
pub struct WaterGround<'a> {
    pub colliders: Option<&'a ColliderGround>,
    pub terrain: Option<&'a CookedTerrainField>,
}

impl<'a> WaterGround<'a> {
    /// No ground: every body is as deep as its info texture says.
    pub const NONE: Self = Self { colliders: None, terrain: None };

    /// The colliders alone.
    pub fn of(colliders: &'a ColliderGround) -> Self {
        Self { colliders: Some(colliders), terrain: None }
    }

    /// Under a water surface at `surface` over `(x, z)`, as [`ColliderGround::under`] answers with the terrain's
    /// ground as one face more: the highest of a collider face and the terrain at or below the surface is the
    /// bed, and either standing above it covers the point. A point inside a closed solid is land whatever lies
    /// under it, and a hole in the terrain, or a point off it, has no terrain there.
    pub fn under(&self, x: f32, z: f32, surface: f32) -> (Option<f64>, bool) {
        if self.colliders.is_some_and(|colliders| colliders.in_solid(x, z, surface)) {
            return (None, true);
        }
        let (mut bed, mut covered) =
            self.colliders.map_or((None, false), |colliders| colliders.under_faces(x, z, surface));
        if let Some(height) = self.terrain.and_then(|terrain| terrain.height_at(x, z)) {
            let height = f64::from(height);
            if height > f64::from(surface) {
                covered = true;
            } else if bed.is_none_or(|bed| height > bed) {
                bed = Some(height);
            }
        }
        (bed, covered)
    }

    /// How far the ground stands over a surface at `surface` at `(x, z)`, in metres (M6 H8a): the terrain's there, or
    /// the lowest collider face over it; `None` inside a closed solid or where none stands over it.
    pub fn over(&self, x: f32, z: f32, surface: f32) -> Option<f64> {
        if self.colliders.is_some_and(|colliders| colliders.in_solid(x, z, surface)) {
            return None;
        }
        let level = f64::from(surface);
        let terrain = self.terrain.and_then(|terrain| terrain.height_at(x, z)).map(f64::from);
        let face = self.colliders.and_then(|colliders| colliders.over(x, z, surface));
        [terrain.filter(|&height| height > level), face]
            .into_iter()
            .flatten()
            .reduce(f64::min)
            .map(|height| height - level)
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static SIZINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Each body's sizes on `cook`, in the document's order: none for the sea (see the [module docs](self#sizes)).
pub fn sizes(bodies: &[WaterBody], cook: Cook) -> Result<Vec<Option<Sizes>>, ZoneCookError> {
    #[cfg(test)]
    SIZINGS.with(|count| count.set(count.get() + 1));
    // A fall always has fine sections, however coarse the rest of the mesh becomes. At the
    // largest finite spacing every ordinary span is already down to its fewest squares.
    let mut minimum = Vec::with_capacity(bodies.len());
    for (index, body) in bodies.iter().enumerate() {
        let least = if body.shape.kind() == WaterKind::Ocean { 0 } else { quads(body, f32::MAX) };
        if least > MAX_QUADS {
            return Err(ZoneCookError::invalid(
                format!("water[{index}].shape"),
                format!("{} needs at least {least} quads, over the limit of {MAX_QUADS}", body.name),
            ));
        }
        minimum.push(least);
    }
    let bytes = minimum.iter().sum::<u64>() * QUAD_BYTES;
    if bytes > mesh_budget(cook) {
        return Err(ZoneCookError::invalid(
            "water",
            format!("the meshes need at least {bytes} bytes, over the budget of {}", mesh_budget(cook)),
        ));
    }
    let mut sizes: Vec<Option<Sizes>> = bodies
        .iter()
        .map(|body| {
            if body.shape.kind() == WaterKind::Ocean {
                return None;
            }
            let mut spacing = spacing(cook);
            while quads(body, spacing) > MAX_QUADS {
                spacing *= 2.0;
            }
            let mut texel = texel(cook);
            while rect(body, texel).sides().iter().any(|&side| side > MAX_INFO_SIDE) {
                texel *= 2.0;
            }
            Some(Sizes { spacing, texel })
        })
        .collect();
    let squares =
        |sizes: &Option<Sizes>, body: &WaterBody| sizes.map_or(0, |sizes| quads(body, sizes.spacing));
    loop {
        let total: u64 =
            sizes.iter().zip(bodies).map(|(sizes, body)| squares(sizes, body) * QUAD_BYTES).sum();
        if total <= mesh_budget(cook) {
            break;
        }
        let mut largest = None;
        let mut most = 0;
        for index in 0..bodies.len() {
            let count = squares(&sizes[index], &bodies[index]);
            if count > minimum[index] && count > most {
                largest = Some(index);
                most = count;
            }
        }
        let largest = largest.expect("over budget with a minimum that fits");
        let sizes = sizes[largest].as_mut().expect("the sea has no squares, so it's never the largest");
        sizes.spacing *= 2.0;
    }
    let texels =
        |sizes: &Option<Sizes>, body: &WaterBody| sizes.map_or(0, |sizes| rect(body, sizes.texel).texels());
    loop {
        let total: u64 =
            sizes.iter().zip(bodies).map(|(sizes, body)| texels(sizes, body) * TEXEL_BYTES).sum();
        if total <= info_budget(cook) {
            return Ok(sizes);
        }
        let mut largest = 0;
        for index in 1..bodies.len() {
            if texels(&sizes[index], &bodies[index]) > texels(&sizes[largest], &bodies[largest]) {
                largest = index;
            }
        }
        let sizes = sizes[largest].as_mut().expect("the sea has no texels, so it's never the largest");
        sizes.texel *= 2.0;
    }
}

/// What the zone's lakes and rivers leave of [`info_budget`] on `cook` for the sea's coast (M6 H2), in bytes.
pub fn sea_room(bodies: &[WaterBody], cook: Cook) -> Result<u64, ZoneCookError> {
    Ok(Sizing::new(bodies, cook)?.room)
}

/// One zone-wide allocation per cook target, shared by recipe keys and mesh cooks.
pub(super) struct Sizing {
    pub sizes: Vec<Option<Sizes>>,
    pub room: u64,
}

impl Sizing {
    pub fn new(bodies: &[WaterBody], cook: Cook) -> Result<Self, ZoneCookError> {
        let sizes = sizes(bodies, cook)?;
        let used: u64 = (sizes.iter().zip(bodies))
            .map(|(sizes, body)| sizes.map_or(0, |sizes| rect(body, sizes.texel).texels() * TEXEL_BYTES))
            .sum();
        Ok(Self { sizes, room: info_budget(cook).saturating_sub(used) })
    }
}

/// What keys the sea's coast (M6 H2) in place of the zone's document: its ID, shape and margin, its cook's
/// texel and the `room` its lakes and rivers leave it, the band's reach, and what its bed lies on, as
/// [`recipe`]'s.
pub fn sea_recipe(body: &WaterBody, cook: Cook, room: u64, terrain: Option<blake3::Hash>) -> blake3::Hash {
    let id = sapphire_core::Name::new(&body.name).as_u64();
    let band = (texel(cook), room, SEA_BAND_DEPTH, SEA_BAND_MARGIN, SEA_SCAN, SEA_MAX_TEXEL);
    let triangulation = crate::nav::TRIANGULATION;
    let encoded = sapphire_serialize::postcard::to_allocvec(&(
        id,
        &body.shape,
        body.shore_margin,
        band,
        triangulation,
        terrain.map(|terrain| *terrain.as_bytes()),
    ));
    blake3::hash(&encoded.expect("a sea's recipe always encodes"))
}

/// Cooks the sea's coast on `cook` (M6 H2, see the [module docs](self#the-seas-coast)), its bed on `ground`, in
/// `room` bytes: no mesh, and its band's info texture, bounded at its surface.
pub fn cook_sea(body: &WaterBody, ground: WaterGround<'_>, cook: Cook, room: u64) -> WaterMesh {
    let WaterShape::Ocean { height } = body.shape else { unreachable!("only the sea cooks a coast") };
    let band = shallows(ground, height, texel(cook)).and_then(|(min, max)| {
        let mut size = texel(cook);
        loop {
            let band = Rect::over(min, max, size);
            if band.sides().iter().all(|&side| side <= MAX_INFO_SIDE) && band.texels() * TEXEL_BYTES <= room {
                return Some(band);
            }
            if size >= SEA_MAX_TEXEL {
                return None;
            }
            size *= 2.0;
        }
    });
    let info = match band {
        Some(band) => {
            let mut info = info_over(body, ground, band);
            let (width, height) = (info.width as usize, info.height as usize);
            // The ring: land beside land (a negative shore distance in from it), so the map reads dry inland past
            // the band, and open sea elsewhere. `Rect::over`'s ring makes both sides at least three.
            for j in 0..height {
                for i in 0..width {
                    if i == 0 || j == 0 || i == width - 1 || j == height - 1 {
                        let inner = info.texels[j.clamp(1, height - 2) * width + i.clamp(1, width - 2)];
                        let [_, shore, ..] = drawn::read(inner);
                        info.texels[j * width + i] = if shore < 0.0 { INLAND } else { OPEN_SEA };
                    }
                }
            }
            info
        }
        None => InfoTexture {
            origin: [0.0; 2],
            texel: texel(cook),
            width: 1,
            height: 1,
            flow_scale: 0.0,
            texels: vec![OPEN_SEA],
        },
    };
    let far =
        [info.origin[0] + info.width as f32 * info.texel, info.origin[1] + info.height as f32 * info.texel];
    WaterMesh {
        body: sapphire_core::Name::new(&body.name).as_u64(),
        kind: WaterKind::Ocean,
        vertices: Vec::new(),
        indices: Vec::new(),
        bounds_min: [info.origin[0], height, info.origin[1]],
        bounds_max: [far[0], height, far[1]],
        info,
    }
}

/// Where the sea at `height` meets its coast on `ground`, from and to, in metres, grown by [`SEA_BAND_MARGIN`]:
/// around each point of a scan [`SEA_SCAN`] texels of `texel` apart over the ground's extent whose bed lies under
/// the surface shallower than [`SEA_BAND_DEPTH`], or whose water meets land beside it; a point with no floor is
/// neither. None with no ground or no such point.
fn shallows(ground: WaterGround<'_>, height: f32, texel: f32) -> Option<([f64; 2], [f64; 2])> {
    // Visit only grid centres over occupied buckets and terrain cells. Probe a deep
    // sample's neighbours on demand, including those beyond its bucket. Overlaps are
    // harmless as we take the union of the extents and always query the combined ground.
    let colliders = ground.colliders.into_iter().flat_map(ColliderGround::occupied);
    let terrain = ground.terrain.into_iter().flat_map(|field| {
        let size = f64::from(field.side.saturating_sub(1) as f32 * field.spacing);
        field.cells.iter().map(move |cell| (cell.coord.map(|at| f64::from(at) * size), size))
    });
    let step = f64::from(texel * SEA_SCAN);
    let surface = f64::from(height);
    let land = |x: f64, z: f64| match ground.under(x as f32, z as f32, height) {
        (Some(bed), false) => bed >= surface,
        (None, false) => false,
        (_, true) => true,
    };
    let mut found: Option<([f64; 2], [f64; 2])> = None;
    for ([west, south], size) in colliders.chain(terrain) {
        let indices =
            |low: f64| ((low / step - 0.5).ceil() as i64)..=(((low + size) / step - 0.5).floor() as i64);
        for j in indices(south) {
            for i in indices(west) {
                let [x, z] = [i, j].map(|at| (at as f64 + 0.5) * step);
                let (Some(bed), false) = ground.under(x as f32, z as f32, height) else { continue };
                if bed >= surface {
                    continue;
                }
                if surface - bed >= f64::from(SEA_BAND_DEPTH)
                    && !(land(x - step, z) || land(x + step, z) || land(x, z - step) || land(x, z + step))
                {
                    continue;
                }
                let reach = 0.5 * step + SEA_BAND_MARGIN;
                let (from, to) = ([x - reach, z - reach], [x + reach, z + reach]);
                found = Some(match found {
                    None => (from, to),
                    Some((low, high)) => {
                        ([low[0].min(from[0]), low[1].min(from[1])], [high[0].max(to[0]), high[1].max(to[1])])
                    }
                });
            }
        }
    }
    found
}

fn frozen_river(body: &WaterBody) -> bool {
    body.surface == sapphire_zone::WaterSurface::Frozen && body.shape.kind() == WaterKind::River
}

/// Cooks a body's drawn surface at `sizes`, its bed on `ground`, the zone's colliders and terrain: the mesh, or
/// what's wrong with the body, by its field under `water[i]`.
pub fn cook(body: &WaterBody, ground: WaterGround<'_>, sizes: Sizes) -> Result<WaterMesh, (String, String)> {
    let (vertices, indices) = match &body.shape {
        WaterShape::Lake { outline, height } => lake(outline, *height, body.shore_margin, sizes.spacing)?,
        WaterShape::River { points } if frozen_river(body) => {
            // Ice has no flowing ribbon or wave displacement. Keep each collision triangle
            // on its own plane, even where the same XZ occurs at different elevations.
            let (points, faces) = river_ice(points, MIN_TRIANGLE_AREA);
            let vertices = points
                .into_iter()
                .map(|point| WaterVertex { position: point.to_array(), uv: [point.x, point.z] })
                .collect();
            (vertices, faces.into_iter().flatten().collect())
        }
        WaterShape::River { points } => river(points, body.shore_margin, sizes.spacing)?,
        WaterShape::Ocean { .. } => unreachable!("the sea has no sizes"),
    };
    let mut bounds_min = [f32::INFINITY; 3];
    let mut bounds_max = [f32::NEG_INFINITY; 3];
    for vertex in &vertices {
        for axis in 0..3 {
            bounds_min[axis] = bounds_min[axis].min(vertex.position[axis]);
            bounds_max[axis] = bounds_max[axis].max(vertex.position[axis]);
        }
    }
    Ok(WaterMesh {
        body: sapphire_core::Name::new(&body.name).as_u64(),
        kind: body.shape.kind(),
        vertices,
        indices,
        bounds_min,
        bounds_max,
        info: info(body, ground, sizes.texel),
    })
}

/// A body's drawn bounds on the ground plane: around its grown outline's corners, or its ribbon's banks' and its
/// volume's.
fn drawn(body: &WaterBody) -> ([f64; 2], [f64; 2]) {
    let corners: Vec<[f64; 2]> = match &body.shape {
        WaterShape::Lake { outline, .. } => {
            grow(outline, body.shore_margin).iter().map(|corner| corner.map(f64::from)).collect()
        }
        // And its volume's, whose round ends reach half a width past its first and last points, which its info
        // texture covers.
        WaterShape::River { points } => {
            let (min, max) = body.shape.bounds();
            if frozen_river(body) {
                return (min.map(f64::from), max.map(f64::from));
            }
            let mut corners = bank_corners(points, body.shore_margin);
            corners.extend([min, max].map(|corner| corner.map(f64::from)));
            corners
        }
        WaterShape::Ocean { .. } => unreachable!("the sea isn't drawn"),
    };
    corners.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(low, high), corner| {
        ([low[0].min(corner[0]), low[1].min(corner[1])], [high[0].max(corner[0]), high[1].max(corner[1])])
    })
}

/// The squares of side `size` a span of the ground covers, along one axis: the first and the last.
fn span(min: f64, max: f64, size: f64) -> (i64, i64) {
    ((min / size).floor() as i64, (max / size).floor() as i64)
}

/// How many squares a body's mesh is cut into at `spacing`.
fn quads(body: &WaterBody, spacing: f32) -> u64 {
    let size = f64::from(spacing);
    match &body.shape {
        WaterShape::River { points } if frozen_river(body) => {
            // The sheet's tessellation is independent of spacing. Charge its exact size
            // in whole quads, three vertices and three indices for every triangle.
            let (vertices, faces) = river_ice(points, MIN_TRIANGLE_AREA);
            let bytes = vertices.len() * size_of::<WaterVertex>() + faces.len() * size_of::<[u32; 3]>();
            (bytes as u64).div_ceil(QUAD_BYTES)
        }
        WaterShape::River { points } => {
            let sections: u64 = points
                .windows(2)
                .map(|pair| (length(pair[0].at, pair[1].at) / size).ceil().max(1.0) as u64)
                .sum();
            // A fall's sections a fall's step apart along the water over it and beside it (M6 H8b).
            let fine: u64 = points
                .windows(2)
                .filter(|pair| stretch_falls(pair[0].at, pair[1].at))
                .map(|pair| {
                    let (across, rise) =
                        (length(pair[0].at, pair[1].at), f64::from(pair[0].at[1] - pair[1].at[1]));
                    (((across * across + rise * rise).sqrt() + 2.0 * FALL_REACH) / fall_step(size)).ceil()
                        as u64
                })
                .sum();
            let sections = sections + fine;
            let ends = if body.shore_margin > 0.0 { 2 } else { 0 };
            sections.saturating_add(ends).saturating_mul(columns(points, body.shore_margin, spacing))
        }
        _ => {
            let (min, max) = drawn(body);
            let (x0, x1) = span(min[0], max[0], size);
            let (z0, z1) = span(min[1], max[1], size);
            ((x1 - x0 + 1) as u64).saturating_mul((z1 - z0 + 1) as u64)
        }
    }
}

/// An info texture's place: its first texel's corner, in texels of `texel`, and its sides.
#[derive(Clone, Copy, Debug)]
struct Rect {
    first: [i64; 2],
    size: [i64; 2],
    texel: f64,
}

impl Rect {
    /// The place over the ground from `min` to `max` at `texel`, a texel past it each way.
    fn over(min: [f64; 2], max: [f64; 2], texel: f32) -> Self {
        let size = f64::from(texel);
        let (x0, x1) = span(min[0], max[0], size);
        let (z0, z1) = span(min[1], max[1], size);
        let side = |low: i64, high: i64| high.saturating_sub(low).saturating_add(3);
        Rect {
            first: [x0.saturating_sub(1), z0.saturating_sub(1)],
            size: [side(x0, x1), side(z0, z1)],
            texel: size,
        }
    }

    fn sides(self) -> [u32; 2] {
        self.size.map(|side| u32::try_from(side).unwrap_or(u32::MAX))
    }

    fn texels(self) -> u64 {
        self.size[0] as u64 * self.size[1] as u64
    }

    /// Texel `(i, j)`'s centre: exact, a texel being a power of two.
    fn centre(self, i: i64, j: i64) -> [f32; 2] {
        [self.first[0].saturating_add(i) as f64, self.first[1].saturating_add(j) as f64]
            .map(|corner| ((corner + 0.5) * self.texel) as f32)
    }
}

/// The info texture's place over a body's drawn bounds, a texel past them each way.
fn rect(body: &WaterBody, texel: f32) -> Rect {
    let (min, max) = drawn(body);
    Rect::over(min, max, texel)
}

/// The distance across the ground between two of a river's points.
fn length(from: [f32; 3], to: [f32; 3]) -> f64 {
    let (dx, dz) = (f64::from(to[0]) - f64::from(from[0]), f64::from(to[2]) - f64::from(from[2]));
    (dx * dx + dz * dz).sqrt()
}

/// How many columns a river's ribbon is cut into across at `spacing`: as many as its widest point needs.
fn columns(points: &[RiverPoint], margin: f32, spacing: f32) -> u64 {
    let widest =
        points.iter().map(|point| f64::from(point.width) + 2.0 * f64::from(margin)).fold(0.0, f64::max);
    (widest / f64::from(spacing)).ceil().max(1.0) as u64
}

/// Twice the signed area of `a`, `b`, `c` on the ground plane, `(x, z)`: positive when they run anticlockwise
/// as `(x, z)` reads (which faces down, `+y` being `z × x`). Exact for `f32` inputs: each difference and product
/// is, and the one subtraction rounds without crossing zero.
fn orient(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// A mesh being made: vertices by their `(x, z)`'s bits, triangles facing up.
struct Builder {
    vertices: Vec<WaterVertex>,
    indices: Vec<u32>,
    by_place: BTreeMap<[u32; 2], u32>,
}

impl Builder {
    fn new() -> Self {
        Self { vertices: Vec::new(), indices: Vec::new(), by_place: BTreeMap::new() }
    }

    /// A lake's vertex at `(x, z)`, its UV its place, made once.
    fn lake_vertex(&mut self, [x, z]: [f32; 2], height: f32) -> u32 {
        let next = self.vertices.len() as u32;
        let index = *self.by_place.entry([x.to_bits(), z.to_bits()]).or_insert(next);
        if index == next {
            self.vertices.push(WaterVertex { position: [x, height, z], uv: [x, z] });
        }
        index
    }

    /// A triangle of three lake points in anticlockwise order as `(x, z)` reads them, unless it has no area once
    /// its corners are `f32`, wound to face up.
    fn lake_triangle(&mut self, corners: [[f64; 2]; 3], height: f32) {
        let corners = corners.map(|[x, z]| [x as f32, z as f32]);
        let wide = corners.map(|corner| corner.map(f64::from));
        if orient(wide[0], wide[1], wide[2]) <= 0.0 {
            return;
        }
        let [a, b, c] = corners.map(|corner| self.lake_vertex(corner, height));
        self.indices.extend([a, c, b]);
    }
}

/// A lake's mesh: its outline grown by `margin`, triangulated and cut by the grid of `spacing` (see
/// [`sapphire_zone::water::drawn`]).
fn lake(
    outline: &[[f32; 2]],
    height: f32,
    margin: f32,
    spacing: f32,
) -> Result<(Vec<WaterVertex>, Vec<u32>), (String, String)> {
    let grown = grow(outline, margin);
    check_outline_points(&grown).map_err(|problem| {
        let problem =
            format!("the outline grown by it meets itself, so its surface can't be drawn: {problem}");
        ("shore_margin".to_owned(), problem)
    })?;
    let points: Vec<[f64; 2]> = grown.iter().map(|point| point.map(f64::from)).collect();
    // The check above rounds as the document's does; the clipper's orientations are exact, so an outline grown
    // to only just meet itself can pass the one and fail the other, and it's the margin's still.
    let triangles = ear_clip(&points).ok_or_else(|| {
        let problem = "the outline grown by it only just meets itself, so its surface can't be drawn";
        ("shore_margin".to_owned(), problem.to_owned())
    })?;

    let size = f64::from(spacing);
    let (low, high) =
        points.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(low, high), point| {
            ([low[0].min(point[0]), low[1].min(point[1])], [high[0].max(point[0]), high[1].max(point[1])])
        });
    let (x0, x1) = span(low[0], high[0], size);
    let (z0, z1) = span(low[1], high[1], size);
    let square = |x: i64, z: i64| {
        let min = [x as f64 * size, z as f64 * size];
        (min, [(x + 1) as f64 * size, (z + 1) as f64 * size])
    };

    // The squares an edge of a triangle touches, closed, the outline's and the diagonals between: only there is
    // a square cut, and there each triangle over it is clipped to it. A square none touches lies wholly in one
    // triangle or out of them all, so its corners are its neighbours' too and the mesh has no T-junction.
    let mut cut: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let edges = triangles.iter().flat_map(|triangle| (0..3).map(|k| (triangle[k], triangle[(k + 1) % 3])));
    for (from, to) in edges {
        let (a, b) = (points[from], points[to]);
        let (ex0, ex1) = span(a[0].min(b[0]), a[0].max(b[0]), size);
        let (ez0, ez1) = span(a[1].min(b[1]), a[1].max(b[1]), size);
        for z in ez0..=ez1 {
            for x in ex0..=ex1 {
                let (min, max) = square(x, z);
                let sides = [min, [max[0], min[1]], max, [min[0], max[1]]].map(|corner| orient(a, b, corner));
                if !(sides.iter().all(|&side| side > 0.0) || sides.iter().all(|&side| side < 0.0)) {
                    cut.entry((x, z)).or_default();
                }
            }
        }
    }
    for (index, triangle) in triangles.iter().enumerate() {
        let corners = triangle.map(|corner| points[corner]);
        let (low, high) =
            corners.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(low, high), c| {
                ([low[0].min(c[0]), low[1].min(c[1])], [high[0].max(c[0]), high[1].max(c[1])])
            });
        let (tx0, tx1) = span(low[0], high[0], size);
        let (tz0, tz1) = span(low[1], high[1], size);
        for z in tz0..=tz1 {
            for x in tx0..=tx1 {
                if let Some(over) = cut.get_mut(&(x, z)) {
                    over.push(index);
                }
            }
        }
    }

    let mut mesh = Builder::new();
    for z in z0..=z1 {
        for x in x0..=x1 {
            let (min, max) = square(x, z);
            let corners = [min, [max[0], min[1]], max, [min[0], max[1]]];
            match cut.get(&(x, z)) {
                // A square no edge touches is wholly in or wholly out: its middle says which.
                None => {
                    if inside(&points, [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5]) {
                        mesh.lake_triangle([corners[0], corners[1], corners[2]], height);
                        mesh.lake_triangle([corners[0], corners[2], corners[3]], height);
                    }
                }
                Some(over) => {
                    for &triangle in over {
                        let clipped = clip(triangles[triangle].map(|corner| points[corner]), min, max);
                        for piece in fan(&clipped) {
                            mesh.lake_triangle(piece, height);
                        }
                    }
                }
            }
        }
    }
    Ok((mesh.vertices, mesh.indices))
}

/// An outline grown outward by `margin`, anticlockwise as `(x, z)` reads it whichever way it ran: each edge
/// moved out by `margin`, a convex corner mitred up to [`MITRE_LIMIT`] times the margin and bevelled past it,
/// a concave one mitred. With no margin, the outline itself.
fn grow(outline: &[[f32; 2]], margin: f32) -> Vec<[f32; 2]> {
    let count = outline.len();
    let point = |index: usize| outline[index % count].map(f64::from);
    let twice_area: f64 = (0..count)
        .map(|index| {
            let (a, b) = (point(index), point(index + 1));
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    let ordered: Vec<[f64; 2]> = if twice_area >= 0.0 {
        (0..count).map(point).collect()
    } else {
        (0..count).rev().map(point).collect()
    };
    if margin == 0.0 {
        return ordered.iter().map(|point| point.map(|value| value as f32)).collect();
    }
    let margin = f64::from(margin);
    let direction = |from: [f64; 2], to: [f64; 2]| {
        let (dx, dz) = (to[0] - from[0], to[1] - from[1]);
        let length = (dx * dx + dz * dz).sqrt();
        [dx / length, dz / length]
    };
    // Out of an anticlockwise outline: to the right of each edge as it runs.
    let outward = |[dx, dz]: [f64; 2]| [dz, -dx];
    let mut grown = Vec::with_capacity(count * 2);
    for index in 0..count {
        let (before, at, after) =
            (ordered[(index + count - 1) % count], ordered[index], ordered[(index + 1) % count]);
        let (into, out) = (direction(before, at), direction(at, after));
        let (n0, n1) = (outward(into), outward(out));
        let dot = n0[0] * n1[0] + n0[1] * n1[1];
        let convex = into[0] * out[1] - into[1] * out[0] > 0.0;
        // A mitre's length is the margin over the cosine of half the turn, `sqrt(2 / (1 + dot))`.
        if convex && (1.0 + dot) * MITRE_LIMIT * MITRE_LIMIT < 2.0 {
            grown.push([at[0] + n0[0] * margin, at[1] + n0[1] * margin]);
            grown.push([at[0] + n1[0] * margin, at[1] + n1[1] * margin]);
        } else {
            let scale = margin / (1.0 + dot);
            grown.push([at[0] + (n0[0] + n1[0]) * scale, at[1] + (n0[1] + n1[1]) * scale]);
        }
    }
    grown.iter().map(|point| point.map(|value| value as f32)).collect()
}

/// An anticlockwise simple polygon's triangles, by ear clipping from its first corner each time, each
/// anticlockwise; a corner the polygon has in line with its neighbours goes without one. A corner that only comes to
/// lie in line once its other triangles are cut waits for an ear beside it, or it would stand partway along a
/// triangle's edge and open a crack there. `None` only if no ear is found, which exact orientations rule out for a
/// simple polygon.
fn ear_clip(points: &[[f64; 2]]) -> Option<Vec<[usize; 3]>> {
    let mut ring: Vec<usize> = (0..points.len()).collect();
    let mut triangles = Vec::with_capacity(points.len());
    let mut used = vec![false; points.len()];
    while ring.len() > 3 {
        let count = ring.len();
        let ear = (0..count).find_map(|k| {
            let (a, b, c) = (ring[(k + count - 1) % count], ring[k], ring[(k + 1) % count]);
            let turn = orient(points[a], points[b], points[c]);
            if turn == 0.0 && !used[b] {
                return Some((k, None));
            }
            let blocked = turn <= 0.0
                || ring.iter().any(|&other| {
                    other != a
                        && other != b
                        && other != c
                        && within(points[other], [points[a], points[b], points[c]])
                });
            (!blocked).then_some((k, Some([a, b, c])))
        })?;
        if let Some(corners) = ear.1 {
            for corner in corners {
                used[corner] = true;
            }
            triangles.push(corners);
        }
        ring.remove(ear.0);
    }
    if orient(points[ring[0]], points[ring[1]], points[ring[2]]) > 0.0 {
        triangles.push([ring[0], ring[1], ring[2]]);
    }
    Some(triangles)
}

/// Whether `point` lies in an anticlockwise triangle, its edges included.
fn within(point: [f64; 2], [a, b, c]: [[f64; 2]; 3]) -> bool {
    orient(a, b, point) >= 0.0 && orient(b, c, point) >= 0.0 && orient(c, a, point) >= 0.0
}

/// Whether `point` lies inside a polygon, by the crossings of a ray toward +X, as the water query counts them.
fn inside(points: &[[f64; 2]], [x, z]: [f64; 2]) -> bool {
    let mut odd = false;
    let mut previous = points[points.len() - 1];
    for &next in points {
        if (previous[1] > z) != (next[1] > z) {
            let crossing =
                previous[0] + (z - previous[1]) * (next[0] - previous[0]) / (next[1] - previous[1]);
            if x < crossing {
                odd = !odd;
            }
        }
        previous = next;
    }
    odd
}

/// What a clipped polygon's edge runs along: one of its triangle's edges (from corner `k` to the next), or a
/// side of the square (where `axis` is `at`).
#[derive(Clone, Copy)]
enum Along {
    Edge(usize),
    Side(usize, f64),
}

/// Where the edge from `a` to `b` crosses the line where `axis` is `bound`, its other coordinate rounded to
/// `f32` as a vertex's is: from its ends in a fixed order, so the squares either side of the line and the
/// triangles either side of a diagonal find the same point, bit for bit.
fn crossing(a: [f64; 2], b: [f64; 2], axis: usize, bound: f64) -> [f64; 2] {
    let (a, b) = if (a[0], a[1]) <= (b[0], b[1]) { (a, b) } else { (b, a) };
    let other = 1 - axis;
    let t = (bound - a[axis]) / (b[axis] - a[axis]);
    let mut point = [0.0; 2];
    point[axis] = bound;
    point[other] = f64::from((a[other] + (b[other] - a[other]) * t) as f32);
    point
}

/// An anticlockwise triangle clipped to the square from `min` to `max`: a polygon, anticlockwise, of none to
/// seven corners, each a corner of the triangle or of the square or where an edge of the triangle crosses a
/// side, computed from the triangle's own edge ([`crossing`]), never from an edge already clipped.
fn clip(triangle: [[f64; 2]; 3], min: [f64; 2], max: [f64; 2]) -> Vec<[f64; 2]> {
    let mut polygon: Vec<([f64; 2], Along)> = (0..3).map(|k| (triangle[k], Along::Edge(k))).collect();
    // Each side as (axis, bound, whether inside is above it).
    for (axis, bound, above) in [(0, min[0], true), (0, max[0], false), (1, min[1], true), (1, max[1], false)]
    {
        if polygon.is_empty() {
            break;
        }
        let keep = |point: [f64; 2]| if above { point[axis] >= bound } else { point[axis] <= bound };
        let mut next = Vec::with_capacity(polygon.len() + 1);
        for index in 0..polygon.len() {
            let ((from, along), to) = (polygon[index], polygon[(index + 1) % polygon.len()].0);
            let cross = || match along {
                Along::Edge(k) => crossing(triangle[k], triangle[(k + 1) % 3], axis, bound),
                Along::Side(side, at) => {
                    let mut corner = [0.0; 2];
                    corner[axis] = bound;
                    corner[side] = at;
                    corner
                }
            };
            match (keep(from), keep(to)) {
                (true, true) => next.push((from, along)),
                (true, false) => {
                    next.push((from, along));
                    next.push((cross(), Along::Side(axis, bound)));
                }
                (false, true) => next.push((cross(), along)),
                (false, false) => {}
            }
        }
        polygon = next;
    }
    let mut corners: Vec<[f64; 2]> = Vec::with_capacity(polygon.len());
    for (point, _) in polygon {
        if corners.last() != Some(&point) {
            corners.push(point);
        }
    }
    if corners.len() > 1 && corners.first() == corners.last() {
        corners.pop();
    }
    corners
}

/// A clipped polygon's triangles, each anticlockwise: ears cut from a corner that turns, never one that would
/// leave the rest in a line. So every corner on a side, of the square or of a diagonal, stays a corner of a
/// triangle there, as the polygon beside it has it.
fn fan(polygon: &[[f64; 2]]) -> Vec<[[f64; 2]; 3]> {
    let mut ring = polygon.to_vec();
    let mut pieces = Vec::with_capacity(ring.len());
    while ring.len() > 3 {
        let count = ring.len();
        let ear = (0..count).find(|&k| {
            let (a, b, c) = (ring[(k + count - 1) % count], ring[k], ring[(k + 1) % count]);
            orient(a, b, c) > 0.0 && ring.iter().any(|&other| orient(a, c, other) != 0.0 && other != b)
        });
        let Some(k) = ear else { return pieces };
        pieces.push([ring[(k + count - 1) % count], ring[k], ring[(k + 1) % count]]);
        ring.remove(k);
    }
    if ring.len() == 3 && orient(ring[0], ring[1], ring[2]) > 0.0 {
        pieces.push([ring[0], ring[1], ring[2]]);
    }
    pieces
}

/// One cross-section of a river's ribbon: its middle, the way across it (to the right, looking downstream),
/// how far its banks reach along that way and as the UV counts it, its surface and how far along it is.
#[derive(Clone, Copy)]
struct Section {
    middle: [f64; 2],
    across: [f64; 2],
    reach: f64,
    half: f64,
    height: f64,
    along: f64,
}

/// A river point's `(x, z)`.
pub(super) fn xz(points: &[RiverPoint], index: usize) -> [f64; 2] {
    [f64::from(points[index].at[0]), f64::from(points[index].at[2])]
}

/// How far a river's drawn banks lie from its middle at a point, as it runs straight: half its width and its
/// margin.
fn half(points: &[RiverPoint], index: usize, margin: f32) -> f64 {
    f64::from(points[index].width) * 0.5 + f64::from(margin)
}

/// The way to the right of `way`, looking along it from above.
pub(super) fn right([dx, dz]: [f64; 2]) -> [f64; 2] {
    [-dz, dx]
}

/// Each stretch of a river: the way it runs, a unit vector across the ground, and its length.
pub(super) fn stretches(points: &[RiverPoint]) -> Vec<([f64; 2], f64)> {
    (0..points.len() - 1)
        .map(|index| {
            let (from, to) = (xz(points, index), xz(points, index + 1));
            let length = length(points[index].at, points[index + 1].at);
            ([(to[0] - from[0]) / length, (to[1] - from[1]) / length], length)
        })
        .collect()
}

/// A river's cross-section at one of its points.
#[derive(Clone, Copy)]
struct Frame {
    /// The way across, to the right looking downstream, halfway between its two stretches' at a bend.
    across: [f64; 2],
    /// How much farther its banks lie along `across` than half its width, so each stays that far from both
    /// stretches: one over the cosine of half the turn.
    mitre: f64,
    /// How far the inner bank's corner falls back along each stretch, as a share of its half width: the
    /// tangent of half the turn, 0 at its ends.
    fold: f64,
    /// Which bank is the inner one: 1 for the right (the river turning right), -1 for the left, 0 at its ends.
    inner: f64,
}

/// Each point's frame, or the point at which the river turns back on itself.
fn frames(points: &[RiverPoint], stretches: &[([f64; 2], f64)]) -> Result<Vec<Frame>, usize> {
    let count = points.len();
    (0..count)
        .map(|index| {
            if index == 0 || index == count - 1 {
                let across = right(stretches[index.min(count - 2)].0);
                return Ok(Frame { across, mitre: 1.0, fold: 0.0, inner: 0.0 });
            }
            let (into, out) = (stretches[index - 1].0, stretches[index].0);
            let dot = into[0] * out[0] + into[1] * out[1];
            if dot <= -0.999_999 {
                return Err(index);
            }
            let sum = [into[0] + out[0], into[1] + out[1]];
            let length = (sum[0] * sum[0] + sum[1] * sum[1]).sqrt();
            let middle = [sum[0] / length, sum[1] / length];
            let cosine = middle[0] * out[0] + middle[1] * out[1];
            let turn = into[0] * out[1] - into[1] * out[0];
            let fold = turn.abs() / (1.0 + dot);
            // `right` of +X is +Z, so a turn toward it, anticlockwise as `(x, z)` reads, has the right bank inside.
            let inner = if turn > 0.0 {
                1.0
            } else if turn < 0.0 {
                -1.0
            } else {
                0.0
            };
            Ok(Frame { across: right(middle), mitre: 1.0 / cosine, fold, inner })
        })
        .collect()
}

/// The corners of a river's drawn banks, around which its whole ribbon lies: each point's mitred banks, each
/// stretch's banks square to it at both ends, and its ends grown by `margin`.
fn bank_corners(points: &[RiverPoint], margin: f32) -> Vec<[f64; 2]> {
    let stretches = stretches(points);
    let Ok(frames) = frames(points, &stretches) else {
        let (min, max) = WaterShape::River { points: points.to_vec() }.bounds();
        let grow = f64::from(margin);
        return vec![min.map(|value| f64::from(value) - grow), max.map(|value| f64::from(value) + grow)];
    };
    let banks = |middle: [f64; 2], across: [f64; 2], reach: f64| {
        [-1.0, 1.0].map(|side| [middle[0] + across[0] * reach * side, middle[1] + across[1] * reach * side])
    };
    let mut corners = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        corners.extend(banks(xz(points, index), frame.across, half(points, index, margin) * frame.mitre));
    }
    for (index, &(way, _)) in stretches.iter().enumerate() {
        for end in [index, index + 1] {
            corners.extend(banks(xz(points, end), right(way), half(points, end, margin)));
        }
    }
    let grow = f64::from(margin);
    for (end, way) in
        [(0, stretches[0].0.map(|value| -value)), (points.len() - 1, stretches[stretches.len() - 1].0)]
    {
        let at = xz(points, end);
        let middle = [at[0] + way[0] * grow, at[1] + way[1] * grow];
        corners.extend(banks(middle, frames[end].across, half(points, end, margin)));
    }
    corners
}

/// A fall's sections' spacing along the water on a cook whose river is cut at `size` metres (M6 H8b): an eighth
/// of it, from [`FALL_STEP`]'s least to its most, a quarter of a metre on the desktops and half on the phones.
fn fall_step(size: f64) -> f64 {
    (size / 8.0).clamp(FALL_STEP[0], FALL_STEP[1])
}

/// A river's fall as its mesh draws it (M6 H8b): where its sections stand a fall's step apart, along the ribbon's
/// `v`, and the curve its sheet takes, if it takes one.
struct Fall {
    fine: [f64; 2],
    curve: Option<Curve>,
}

/// A fall's sheet, curving (M6 H8b, see [`sapphire_zone::water::drawn`]): `w` metres down the straight line from its
/// lip to its foot, it stands at [`Curve::at`], thrown out in front of the line by `w (1 − w/length) g(w)`, where
/// `g(w) = sin a / (cos a + w sin a / throw)` and `a` is the turn from the reach above into the line, toward the
/// reach above square to the line (`out`). So it leaves the lip along the reach above, level where that is: where the
/// river runs straight on over its lip the throw stays in the line's own upright plane, and where it turns in plan
/// there the throw leans aside with the reach (its first row against the lip's mitred one still a faint crease in the
/// light, the rows square to the line; past a quarter turn it isn't thrown at all). It is never more than `throw` in
/// front of the line, and comes back to it at the foot steeper than it. Nothing upstream of the lip moves:
/// the water stands level to the brink, as the simulation's does. `throw` is small enough on a steep fall that the
/// sheet always moves on downstream, never back under itself, and no row is thrown more than halfway to the foot's
/// turned row (`bend`'s `stop`).
struct Curve {
    lip: [f64; 3],
    /// The lip's and the foot's places along the ribbon's `v`, metres across the ground.
    along: [f64; 2],
    /// The way down the straight line from lip to foot, a unit vector, the way out of it away from the cliff, square
    /// to it, up and toward the reach above, and its length.
    down: [f64; 3],
    out: [f64; 3],
    length: f64,
    /// The sine and cosine of the turn from the reach above into the line.
    turn: [f64; 2],
    throw: f64,
    /// The foot's point among the river's.
    foot: usize,
}

/// A vector's length.
fn magnitude(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `a + b × s`.
fn along3(a: [f64; 3], b: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

impl Curve {
    /// The sheet's point `w` metres down the straight line from its lip, thrown out `most` metres at most.
    fn at(&self, w: f64, most: f64) -> [f64; 3] {
        let [sin, cos] = self.turn;
        let throw = if self.throw > 0.0 && w > 0.0 {
            (w * (1.0 - w / self.length) * sin / (cos + w * sin / self.throw)).min(most)
        } else {
            0.0
        };
        along3(along3(self.lip, self.down, w), self.out, throw)
    }

    /// Stands `sections` on the curve: each past the lip to the foot, its `v` the curve's length from the lip, as
    /// its share of the ground's metres from the lip to the foot, so it meets the ribbon either side with no seam.
    /// A section `stop` metres down the ribbon or past it would cross the foot's turned row (its fold line, the
    /// foot's inner bank), so each is thrown at most halfway to it: the rows keep their order and stay clear.
    fn bend(&self, sections: &mut [Section], stop: f64) {
        let [lip, foot] = self.along;
        let Some(first) = sections.iter().position(|section| section.along > lip) else { return };
        let Some(last) = sections.iter().rposition(|section| section.along <= foot) else { return };
        if first == 0 || last <= first {
            return;
        }
        // How far a metre of throw carries a section across the ground.
        let forward = (self.out[0] * self.out[0] + self.out[2] * self.out[2]).sqrt();
        for section in &mut sections[first..=last] {
            let most =
                if forward > 0.0 { 0.5 * (stop - section.along).max(0.0) / forward } else { f64::INFINITY };
            let point = self.at((section.along - lip) / (foot - lip) * self.length, most);
            section.middle = [point[0], point[2]];
            section.height = point[1];
        }
        let place = |section: &Section| [section.middle[0], section.height, section.middle[1]];
        let steps: Vec<f64> = (first..=last)
            .map(|index| {
                let (from, to) = (place(&sections[index - 1]), place(&sections[index]));
                magnitude([to[0] - from[0], to[1] - from[1], to[2] - from[2]])
            })
            .collect();
        let whole: f64 = steps.iter().sum();
        let (start, end) = (sections[first - 1].along, sections[last].along);
        let mut walked = 0.0;
        for (section, step) in sections[first..last].iter_mut().zip(&steps) {
            walked += step;
            section.along = start + (end - start) * walked / whole;
        }
    }
}

/// A river's falls as its mesh draws them (M6 H8b): each run of stretches [`stretch_falls`] reads as falling, its
/// sections a [`fall_step`] apart over it and [`FALL_REACH`] either side, and its sheet curving where it falls on one
/// line from lip to foot.
fn falls(points: &[RiverPoint], stretches: &[([f64; 2], f64)]) -> Vec<Fall> {
    let place = |index: usize| points[index].at.map(f64::from);
    let mut alongs = vec![0.0];
    for &(_, length) in stretches {
        alongs.push(alongs[alongs.len() - 1] + length);
    }
    let mut falls = Vec::new();
    let mut index = 0;
    while index < stretches.len() {
        if !stretch_falls(points[index].at, points[index + 1].at) {
            index += 1;
            continue;
        }
        let lip = index;
        while index < stretches.len() && stretch_falls(points[index].at, points[index + 1].at) {
            index += 1;
        }
        let foot = index;
        let fine = [alongs[lip] - FALL_REACH, alongs[foot] + FALL_REACH];
        let (top, bottom) = (place(lip), place(foot));
        let line = [bottom[0] - top[0], bottom[1] - top[1], bottom[2] - top[2]];
        let length = magnitude(line);
        let down = line.map(|value| value / length);
        // Only a fall whose points lie on its line curves: its sheet is that line's.
        let straight = (lip + 1..foot).all(|inner| {
            let off = [place(inner)[0] - top[0], place(inner)[1] - top[1], place(inner)[2] - top[2]];
            let beside = dot(off, down);
            magnitude(along3(off, down, -beside)) <= FALL_ON_LINE
        });
        let curve = straight.then(|| {
            // Its level way: the line's, or on a fall straight down, the reach above's.
            let level = |v: [f64; 3]| (v[0] * v[0] + v[2] * v[2]).sqrt();
            let into = if lip > 0 {
                let above = place(lip - 1);
                let way = [top[0] - above[0], top[1] - above[1], top[2] - above[2]];
                way.map(|value| value / magnitude(way))
            } else {
                let flat = level(down);
                if flat > 1e-9 { [down[0] / flat, 0.0, down[2] / flat] } else { [1.0, 0.0, 0.0] }
            };
            let (flat, drop) = (level(down), -down[1]);
            let sideways = if flat > 1e-9 {
                [down[0] / flat, down[2] / flat]
            } else {
                let reach = level(into).max(1e-9);
                [into[0] / reach, into[2] / reach]
            };
            // Square to the line, up and away from the cliff, in its upright plane.
            let upright = [sideways[0] * drop, flat, sideways[1] * drop];
            let cos = dot(into, down).clamp(-1.0, 1.0);
            let sin = (1.0 - cos * cos).max(0.0).sqrt();
            // Leaning aside toward the reach above where the river turns in plan at the lip: `into` is `down cos a`
            // and `out sin a`, so the sheet leaves along it. `aside` is level and square to the line.
            let aside = [-sideways[1], 0.0, sideways[0]];
            let lean = if sin > 0.0 { (dot(into, aside) / sin).clamp(-1.0, 1.0) } else { 0.0 };
            let out = if (lean * FALL_THROW).abs() < FALL_ASIDE {
                upright
            } else {
                let stand = (1.0 - lean * lean).sqrt();
                [0, 1, 2].map(|k| upright[k] * stand + aside[k] * lean)
            };
            // On a steep fall the throw is held to half what keeps the sheet moving on downstream at its foot,
            // where the curve comes back to the line by `throw / length` a metre.
            let forward = if drop > 0.0 { 0.5 * length * flat / drop } else { FALL_THROW };
            Curve {
                lip: top,
                along: [alongs[lip], alongs[foot]],
                down,
                out,
                length,
                turn: [sin, cos],
                // A river turning more than a quarter into its fall would throw its sheet out a step at once past
                // the brink: its sheet is the straight line.
                throw: if cos > 0.0 { FALL_THROW.min(FALL_THROW_SHARE * length).min(forward) } else { 0.0 },
                foot,
            }
        });
        falls.push(Fall { fine, curve });
    }
    falls
}

/// Where a stretch `length` metres across the ground, `along` metres down the ribbon, is cut between its ends, metres
/// from its start: `start` from it and `end` short of its other end it is cut evenly at most `size` apart, and at most
/// `fine` over a fall and beside it, the fall's ends among the cuts.
fn cuts(start: f64, end: f64, length: f64, along: f64, size: f64, fine: f64, falls: &[Fall]) -> Vec<f64> {
    let stop = length - end;
    let mut edges: Vec<f64> = falls
        .iter()
        .flat_map(|fall| fall.fine)
        .map(|edge| edge - along)
        .filter(|&edge| edge > start && edge < stop)
        .collect();
    let within = |at: f64| falls.iter().any(|fall| fall.fine[0] - along <= at && at <= fall.fine[1] - along);
    let mut cuts = Vec::new();
    if edges.is_empty() {
        // A straight run's cuts as they always were.
        let clear = length - start - end;
        let step = if within(start + 0.5 * clear) { fine } else { size };
        let count = (clear / step).ceil().max(1.0) as u32;
        cuts.extend((1..count).map(|cut| start + clear * f64::from(cut) / f64::from(count)));
        return cuts;
    }
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    let mut from = start;
    for to in edges.into_iter().chain([stop]) {
        let span = to - from;
        let step = if within(from + 0.5 * span) { fine } else { size };
        let count = (span / step).ceil().max(1.0) as u32;
        cuts.extend((1..count).map(|cut| from + span * f64::from(cut) / f64::from(count)));
        if to < stop {
            cuts.push(to);
        }
        from = to;
    }
    cuts
}

/// A river's mesh: its ribbon, its banks grown by `margin`, cut by `spacing` (see
/// [`sapphire_zone::water::drawn`]).
fn river(
    points: &[RiverPoint],
    margin: f32,
    spacing: f32,
) -> Result<(Vec<WaterVertex>, Vec<u32>), (String, String)> {
    let count = points.len();
    let xz = |index: usize| xz(points, index);
    let half = |index: usize| half(points, index, margin);
    let columns = columns(points, margin, spacing) as u32;
    let margin = f64::from(margin);
    let stretches = stretches(points);
    let field = |index: usize| format!("shape.points[{index}]");
    let frames = frames(points, &stretches)
        .map_err(|index| (field(index), "the river turns back on itself here".to_owned()))?;
    // A bend's inner bank falls back along the stretch by its fold. Over a fall the ribbon's width changes within a
    // few centimetres of ground, so there the fold is measured at the wider end, or the wider end's corner would
    // stand behind the narrower end's mitred row (M6 H8b's review).
    let folds = |index: usize| {
        let falls = stretch_falls(points[index].at, points[index + 1].at);
        let (near, far) = if falls {
            (half(index).max(half(index + 1)), half(index).max(half(index + 1)))
        } else {
            (half(index), half(index + 1))
        };
        (near * frames[index].fold, far * frames[index + 1].fold)
    };
    for (index, &(_, length)) in stretches.iter().enumerate() {
        let (start, end) = folds(index);
        // The two ends' inner corners fold over each other only on the same bank: an S's lie on opposite ones.
        let same_bank = frames[index].inner == frames[index + 1].inner;
        if start.max(end) > length || (same_bank && start + end > length) {
            let at = if frames[index + 1].fold > 0.0 { index + 1 } else { index };
            let problem = if stretch_falls(points[index].at, points[index + 1].at) {
                // A fall's stretch is a short run of ground, so the turn its ends allow is small: name the fall,
                // the turn and what one end may take (a fold is half × tan(turn / 2)), and where to turn instead.
                let widest = half(index).max(half(index + 1));
                let turn = 2.0 * libm::atan(frames[at].fold).to_degrees();
                let most = 2.0 * libm::atan(length / widest).to_degrees();
                let alone = start.max(end) > length;
                let (end, instead) =
                    if at == index { ("lip", "above the lip") } else { ("foot", "below the foot") };
                if alone {
                    format!(
                        "the river turns {turn:.0}° at this fall's {end}, more than a fall this steep and this wide \
                         allows (at most {most:.0}° at one end); turn it a few metres {instead} instead"
                    )
                } else {
                    // Each end within what it may take alone, but both folding the same bank, which their sum
                    // passes: name both turns.
                    let (lip, foot) = (
                        2.0 * libm::atan(frames[index].fold).to_degrees(),
                        2.0 * libm::atan(frames[index + 1].fold).to_degrees(),
                    );
                    format!(
                        "the river turns {lip:.0}° at this fall's lip and {foot:.0}° at its foot, to one side, more \
                         together than a fall this steep and this wide allows (at most {most:.0}° at one end, less at \
                         each when both turn one way); turn it a few metres above the lip or below the foot instead"
                    )
                }
            } else {
                format!(
                    "the river turns too tightly here for its width: its inner bank folds back over the {length:.2} \
                     m stretch beside it; ease the turn, narrow it or lengthen the stretch"
                )
            };
            return Err((field(at), problem));
        }
    }
    // Two stretches that aren't neighbours mustn't meet: the ribbon would lie over itself there.
    let banks = |index: usize, end: usize| {
        let (way, _) = stretches[index];
        let grown = if margin > 0.0 && (end == 0 || end == count - 1) { margin } else { 0.0 };
        let toward = if end == index { -grown } else { grown };
        let at = xz(end);
        let middle = [at[0] + way[0] * toward, at[1] + way[1] * toward];
        let (across, reach) = (frames[end].across, half(end) * frames[end].mitre);
        [-1.0, 1.0].map(|side| [middle[0] + across[0] * reach * side, middle[1] + across[1] * reach * side])
    };
    let outlines: Vec<[[f64; 2]; 4]> = (0..stretches.len())
        .map(|index| {
            let ([start_left, start_right], [end_left, end_right]) =
                (banks(index, index), banks(index, index + 1));
            [start_left, start_right, end_right, end_left]
        })
        .collect();
    for later in 2..outlines.len() {
        if let Some(earlier) = (0..later - 1).find(|&earlier| overlap(&outlines[earlier], &outlines[later])) {
            let problem = format!(
                "the river's stretch from here meets its stretch from point {earlier}: its banks would lie over \
                 each other, so its surface would be drawn twice there; move them apart or narrow it"
            );
            return Err((field(later), problem));
        }
    }

    let size = f64::from(spacing);
    let falls = falls(points, &stretches);
    let height = |index: usize| f64::from(points[index].at[1]);
    let mut sections = Vec::new();
    let joint = |index: usize, along: f64| Section {
        middle: xz(index),
        across: frames[index].across,
        reach: half(index) * frames[index].mitre,
        half: half(index),
        height: height(index),
        along,
    };
    if margin > 0.0 {
        let (way, _) = stretches[0];
        let start = xz(0);
        sections.push(Section {
            middle: [start[0] - way[0] * margin, start[1] - way[1] * margin],
            along: -margin,
            ..joint(0, 0.0)
        });
    }
    let mut along = 0.0;
    for (index, &(way, length)) in stretches.iter().enumerate() {
        // A bend's inner bank falls back along the stretch by its fold, so the sections between stand clear of
        // both ends' (the check above leaves room), or a square there would turn over.
        let (start, end) = folds(index);
        sections.push(joint(index, along));
        let (from, to) = (xz(index), xz(index + 1));
        // Over a fall and beside it the sections stand a fall's step apart along the water, not the ground.
        let rise = height(index + 1) - height(index);
        let fine = fall_step(size) * length / (length * length + rise * rise).sqrt();
        for cut in cuts(start, end, length, along, size, fine, &falls) {
            let t = cut / length;
            let half = half(index) + (half(index + 1) - half(index)) * t;
            sections.push(Section {
                middle: [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t],
                across: right(way),
                reach: half,
                half,
                height: height(index) + rise * t,
                along: along + length * t,
            });
        }
        along += length;
    }
    sections.push(joint(count - 1, along));
    if margin > 0.0 {
        let (way, _) = stretches[count - 2];
        let end = xz(count - 1);
        sections.push(Section {
            middle: [end[0] + way[0] * margin, end[1] + way[1] * margin],
            along: along + margin,
            ..joint(count - 1, along)
        });
    }
    for curve in falls.iter().filter_map(|fall| fall.curve.as_ref()) {
        curve.bend(&mut sections, curve.along[1] - folds(curve.foot - 1).1);
    }

    let mut vertices = Vec::with_capacity(sections.len() * (columns as usize + 1));
    for section in &sections {
        for column in 0..=columns {
            let share = f64::from(column) / f64::from(columns) * 2.0 - 1.0;
            let out = share * section.reach;
            let position = [
                (section.middle[0] + section.across[0] * out) as f32,
                section.height as f32,
                (section.middle[1] + section.across[1] * out) as f32,
            ];
            let uv = [(share * section.half) as f32, section.along as f32];
            vertices.push(WaterVertex { position, uv });
        }
    }
    let row = columns + 1;
    let mut indices = Vec::with_capacity((sections.len() - 1) * columns as usize * 6);
    for section in 0..sections.len() as u32 - 1 {
        for column in 0..columns {
            let here = section * row + column;
            let (next_column, next_section) = (here + 1, here + row);
            indices.extend([here, next_column, next_section, next_column, next_section + 1, next_section]);
        }
    }
    Ok((vertices, indices))
}

/// Whether two quadrilaterals on the ground plane meet, edges included: an edge of one crosses or touches an
/// edge of the other, or a corner of one lies inside the other.
fn overlap(one: &[[f64; 2]; 4], other: &[[f64; 2]; 4]) -> bool {
    let meet = |p: [f64; 2], q: [f64; 2], r: [f64; 2], s: [f64; 2]| {
        let (a, b) = (orient(p, q, r), orient(p, q, s));
        let (c, d) = (orient(r, s, p), orient(r, s, q));
        if a == 0.0 && b == 0.0 && c == 0.0 && d == 0.0 {
            // In one line: whether their spans along it meet.
            return (0..2).all(|axis| {
                p[axis].min(q[axis]) <= r[axis].max(s[axis]) && r[axis].min(s[axis]) <= p[axis].max(q[axis])
            });
        }
        a * b <= 0.0 && c * d <= 0.0
    };
    fn edges(quad: &[[f64; 2]; 4]) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + '_ {
        (0..4).map(move |k| (quad[k], quad[(k + 1) % 4]))
    }
    if edges(one).any(|(p, q)| edges(other).any(|(r, s)| meet(p, q, r, s))) {
        return true;
    }
    inside(&one[..], other[0]) || inside(&other[..], one[0])
}

/// A body's info texture at `texel` (see [`sapphire_zone::water::drawn`]): its bed on `ground`, or none
/// anywhere with no colliders and no terrain.
fn info(body: &WaterBody, ground: WaterGround<'_>, texel: f32) -> InfoTexture {
    info_over(body, ground, rect(body, texel))
}

/// The water at a point of the ground: the bed's depth under the surface, in metres ([`MAX_DEPTH`] with no floor),
/// and its current. `None` on land.
fn water_at(body: &WaterBody, ground: WaterGround<'_>, [x, z]: [f32; 2]) -> Option<(f64, [f32; 2])> {
    let (surface, current) = body.shape.column(x, z)?;
    let (bed, covered) = ground.under(x, z, surface);
    let surface = f64::from(surface);
    match bed {
        Some(bed) if bed < surface => Some((surface - bed, current)),
        None if !covered => Some((f64::from(MAX_DEPTH), current)),
        _ => None,
    }
}

/// A body's info texture over `rect`, its bed on `ground`.
fn info_over(body: &WaterBody, ground: WaterGround<'_>, rect: Rect) -> InfoTexture {
    let texel = rect.texel as f32;
    let [width, height] = rect.size.map(|side| side as usize);
    let mut wet = vec![false; width * height];
    let mut depth = vec![0.0f64; width * height];
    let mut flow = vec![[0.0f32; 2]; width * height];
    for j in 0..height {
        for i in 0..width {
            let at = rect.centre(i as i64, j as i64);
            let here = j * width + i;
            if let Some((down, current)) = water_at(body, ground, at) {
                (wet[here], depth[here], flow[here]) = (true, down, current);
            }
        }
    }
    let shore = Shore::find(&wet, (width, height), |from, to, share| {
        let ([a, b], [c, d]) = (rect.centre(from[0], from[1]), rect.centre(to[0], to[1]));
        let between = |a: f32, b: f32| (f64::from(a) + (f64::from(b) - f64::from(a)) * share) as f32;
        water_at(body, ground, [between(a, c), between(b, d)]).is_some()
    });
    let squared = shore.distances((width, height), f64::from(REACH) / rect.texel);
    let to_water = distances(&wet, true, width, height);
    let flow_scale = match &body.shape {
        WaterShape::River { points } => points.iter().map(|point| point.speed).fold(0.0, f32::max),
        _ => 0.0,
    };
    let mut texels = Vec::with_capacity(width * height);
    for here in 0..width * height {
        let distance = squared[here].sqrt() * rect.texel;
        if wet[here] {
            texels.push(drawn::texel(depth[here] as f32, distance as f32, flow[here]));
            continue;
        }
        let nearest = to_water[here].map(|(_, nearest)| nearest);
        // Beside the water, how far the ground stands over its surface there.
        let over = nearest.filter(|_| distance < f64::from(REACH)).and_then(|nearest| {
            let (i, j) = ((nearest % width) as i64, (nearest / width) as i64);
            let [x, z] = rect.centre(i, j);
            let (surface, _) = body.shape.column(x, z)?;
            let [x, z] = rect.centre((here % width) as i64, (here / width) as i64);
            ground.over(x, z, surface)
        });
        texels.push(drawn::texel(
            -over.unwrap_or(0.0) as f32,
            -distance as f32,
            nearest.map_or([0.0; 2], |nearest| flow[nearest]),
        ));
    }
    let texel_size = f64::from(texel);
    InfoTexture {
        origin: [rect.first[0] as f64 * texel_size, rect.first[1] as f64 * texel_size]
            .map(|value| value as f32),
        texel,
        width: width as u32,
        height: height as u32,
        flow_scale,
        texels,
    }
}

/// A body's shore across the grid of its info texture's texels' centres (M6 H8a): straight pieces, each from one
/// side of a square of four centres to another, in texels, `(i, j)` at a centre.
struct Shore {
    pieces: Vec<[[f64; 2]; 2]>,
}

impl Shore {
    /// The shore between the texels `wet` says are water and the rest: along each side of a square of four centres
    /// whose ends differ, the crossing where `is_water(from, to, share)`, asked `share` of the way between them, turns
    /// ([`SHORE_HALVINGS`] halvings, from the wet end, so a side two squares share crosses at one point); a square's
    /// two crossings joined, or four, two round each of its wet corners, as if its middle were land.
    fn find(
        wet: &[bool],
        (width, height): (usize, usize),
        is_water: impl Fn([i64; 2], [i64; 2], f64) -> bool,
    ) -> Self {
        let at = |[i, j]: [i64; 2]| wet[j as usize * width + i as usize];
        let crossing = |a: [i64; 2], b: [i64; 2]| {
            let (from, to) = if at(a) { (a, b) } else { (b, a) };
            let (mut low, mut high) = (0.0f64, 1.0f64);
            for _ in 0..SHORE_HALVINGS {
                let middle = 0.5 * (low + high);
                if is_water(from, to, middle) { low = middle } else { high = middle }
            }
            let share = 0.5 * (low + high);
            [0, 1].map(|axis| from[axis] as f64 + (to[axis] - from[axis]) as f64 * share)
        };
        let mut pieces = Vec::new();
        for j in 0..height as i64 - 1 {
            for i in 0..width as i64 - 1 {
                let corners = [[i, j], [i + 1, j], [i + 1, j + 1], [i, j + 1]];
                // The sides whose ends differ, each from a corner to the next round the square.
                let sides: Vec<usize> =
                    (0..4).filter(|&side| at(corners[side]) != at(corners[(side + 1) % 4])).collect();
                let point = |side: usize| crossing(corners[side], corners[(side + 1) % 4]);
                match sides[..] {
                    [one, other] => pieces.push([point(one), point(other)]),
                    // Two wet corners across from each other: each corner `k` lies between sides `k - 1` and `k`.
                    [..] if sides.len() == 4 => {
                        for corner in (0..4).filter(|&corner| at(corners[corner])) {
                            pieces.push([point((corner + 3) % 4), point(corner)]);
                        }
                    }
                    _ => {}
                }
            }
        }
        Self { pieces }
    }

    /// Each centre's squared distance to the nearest piece, in texels, at most `reach` squared.
    fn distances(&self, (width, height): (usize, usize), reach: f64) -> Vec<f64> {
        let mut squared = vec![reach * reach; width * height];
        for &[a, b] in &self.pieces {
            let span = |axis: usize, side: usize| {
                let (low, high) = (a[axis].min(b[axis]) - reach, a[axis].max(b[axis]) + reach);
                low.ceil().max(0.0) as usize..=(high.floor() as usize).min(side - 1)
            };
            let way = [b[0] - a[0], b[1] - a[1]];
            let length = way[0] * way[0] + way[1] * way[1];
            for j in span(1, height) {
                for i in span(0, width) {
                    let from = [i as f64 - a[0], j as f64 - a[1]];
                    let along = from[0] * way[0] + from[1] * way[1];
                    let share = if length > 0.0 { (along / length).clamp(0.0, 1.0) } else { 0.0 };
                    let off = [from[0] - way[0] * share, from[1] - way[1] * share];
                    let here = &mut squared[j * width + i];
                    *here = here.min(off[0] * off[0] + off[1] * off[1]);
                }
            }
        }
        squared
    }
}

/// For each texel of a `width × height` grid, the squared distance in texels to the nearest texel whose `wet`
/// is `sites`, and which that is: the first in a fixed scan of those as near; `None` where there's none at all.
/// Meijster, Roerdink and Hesselink's exact Euclidean transform, in integers: a column's pass, then a row's lower
/// envelope of parabolas.
fn distances(wet: &[bool], sites: bool, width: usize, height: usize) -> Vec<Option<(i64, usize)>> {
    if !wet.contains(&sites) {
        return vec![None; width * height];
    }
    // Past any real distance: a column with no site stands this far from every row.
    let far = (width + height) as i64;
    let mut column = vec![(far, 0usize); width * height];
    for i in 0..width {
        let mut last: Option<usize> = None;
        for j in 0..height {
            if wet[j * width + i] == sites {
                last = Some(j);
            }
            column[j * width + i] = last.map_or((far, 0), |row| ((j - row) as i64, row));
        }
        for j in (0..height.saturating_sub(1)).rev() {
            let (below, row) = column[(j + 1) * width + i];
            if below + 1 < column[j * width + i].0 {
                column[j * width + i] = (below + 1, row);
            }
        }
    }
    let mut out = vec![None; width * height];
    let (mut starts, mut owners) = (vec![0i64; width], vec![0usize; width]);
    for j in 0..height {
        let g = |i: usize| column[j * width + i].0;
        let f = |x: i64, i: usize| (x - i as i64) * (x - i as i64) + g(i) * g(i);
        let separation = |i: usize, u: usize| {
            let (i, u) = (i as i64, u as i64);
            (u * u - i * i + g(u as usize) * g(u as usize) - g(i as usize) * g(i as usize))
                .div_euclid(2 * (u - i))
        };
        let mut q = 0usize;
        owners[0] = 0;
        starts[0] = 0;
        for u in 1..width {
            loop {
                if f(starts[q], owners[q]) <= f(starts[q], u) {
                    let next = 1 + separation(owners[q], u);
                    if next < width as i64 {
                        q += 1;
                        owners[q] = u;
                        starts[q] = next;
                    }
                    break;
                }
                if q == 0 {
                    owners[0] = u;
                    break;
                }
                q -= 1;
            }
        }
        for u in (0..width).rev() {
            let owner = owners[q];
            let (_, row) = column[j * width + owner];
            out[j * width + u] = Some((f(u as i64, owner), row * width + owner));
            if u as i64 == starts[q] && q > 0 {
                q -= 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use sapphire_zone::WaterSurface;
    use sapphire_zone::water::ArchivedWaterKind;
    use sapphire_zone::water::drawn::ArchivedInfoTexture;

    use super::*;
    use crate::nav::Triangle;

    const SIZES: Sizes = Sizes { spacing: 2.0, texel: 1.0 };

    fn body(name: &str, shape: WaterShape, margin: f32) -> WaterBody {
        WaterBody {
            name: name.to_owned(),
            shape,
            surface: WaterSurface::Liquid,
            material: None,
            swim: true,
            probe: None,
            shore_margin: margin,
        }
    }

    fn lake(outline: &[[f32; 2]], height: f32, margin: f32) -> WaterBody {
        body("pond", WaterShape::Lake { outline: outline.to_vec(), height }, margin)
    }

    fn river(points: &[([f32; 3], f32, f32)], margin: f32) -> WaterBody {
        let points = points.iter().map(|&(at, width, speed)| RiverPoint { at, width, speed }).collect();
        body("race", WaterShape::River { points }, margin)
    }

    /// Falls 1 m along its first 20 m stretch, then turns left a quarter for 20 m more, widening from 4 m to 6.
    fn race() -> WaterBody {
        river(
            &[([0.0, 2.0, 0.0], 4.0, 2.0), ([20.0, 1.0, 0.0], 6.0, 2.0), ([20.0, 1.0, 20.0], 6.0, 1.0)],
            1.0,
        )
    }

    /// An L of 64 m², concave at (4, 4).
    const ELL: [[f32; 2]; 6] = [[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]];

    /// A rectangle's two faces at `y`, facing up.
    fn rectangle(min: [f32; 2], max: [f32; 2], y: f32) -> [Triangle; 2] {
        [
            [[min[0], y, min[1]], [min[0], y, max[1]], [max[0], y, max[1]]],
            [[min[0], y, min[1]], [max[0], y, max[1]], [max[0], y, min[1]]],
        ]
    }

    /// A bed 1 m down west of x = 8, and a bank 3 m up east of it, with nothing under the bank.
    fn bed_and_bank() -> ColliderGround {
        let bed = rectangle([-50.0, -50.0], [8.0, 50.0], -1.0);
        let faces: Vec<Triangle> =
            bed.into_iter().chain(rectangle([8.0, -50.0], [50.0, 50.0], 3.0)).collect();
        ColliderGround::new(&faces).expect("small")
    }

    /// Twice each triangle's area as it faces up: positive when it faces up.
    fn facing(mesh: &WaterMesh) -> Vec<f64> {
        mesh.indices
            .chunks(3)
            .map(|triangle| {
                let [a, b, c] =
                    [0, 1, 2].map(|k| mesh.vertices[triangle[k] as usize].position.map(f64::from));
                let (ab, ac) = ([b[0] - a[0], b[2] - a[2]], [c[0] - a[0], c[2] - a[2]]);
                ab[1] * ac[0] - ab[0] * ac[1]
            })
            .collect()
    }

    fn twice_area(points: &[[f32; 2]]) -> f64 {
        let count = points.len();
        (0..count)
            .map(|index| {
                let (a, b) = (points[index].map(f64::from), points[(index + 1) % count].map(f64::from));
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            .abs()
    }

    #[test]
    fn a_frozen_river_draws_every_walkable_triangle_even_at_the_round_ends() {
        use sapphire_gameplay::zone::ice_colliders;
        use sapphire_physics::{ColliderId, Group, PhysicsWorld, QueryFilter, StaticShape};
        use sapphire_serialize::AssetId;
        use sapphire_zone::{Zone, ZoneDocument, ZoneGeometry};

        for (width, drop) in [(10.0, 0.0), (10.0, 2.0), (4.0, 2.0)] {
            for margin in [0.0, 1.0] {
                let text = format!(
                    r#"(type:"sapphire::zone::ZoneDocument",version:2,data:(
                    grid:(cell_size:32.0),water:[(name:"bend",surface:Frozen,shore_margin:{margin:?},
                    shape:River(points:[(at:(-10.0,{drop:?},0.0),width:{width:?}),
                        (at:(0.0,0.0,0.0),width:4.0),(at:(0.0,-{drop:?},10.0),width:4.0)]))]))"#
                );
                let doc = ZoneDocument::from_ron(&text).expect("river");
                let reflections = Some(AssetId::from_bytes([0x77; 16]));
                let zone = doc.cook(ZoneGeometry { reflections, ..ZoneGeometry::default() }).expect("zone");
                let bytes = zone.to_cooked().expect("archives");
                let zone = Zone::read(&bytes).expect("reads");
                let colliders: Vec<_> = ice_colliders(&zone.simulation.water, ColliderId(0)).collect();
                let StaticShape::Mesh { vertices, indices } = &colliders[0].shape else { panic!("a sheet") };
                let body = &doc.water[0];
                let liquid = WaterBody { surface: WaterSurface::Liquid, ..body.clone() };
                for target in [Cook::Desktop, Cook::Mobile] {
                    let sizes = Sizes { spacing: spacing(target), texel: super::texel(target) };
                    assert_ne!(recipe(body, Some(sizes), None), recipe(&liquid, Some(sizes), None));
                    let mesh = cook(body, WaterGround::NONE, sizes).expect("mesh");
                    WaterMesh::read(&mesh.to_cooked().expect("archives")).expect("reads");
                    assert!(
                        mesh.vertices.iter().map(|v| v.position).eq(vertices.iter().map(|v| v.to_array()))
                    );
                    assert!(mesh.indices.iter().eq(indices.iter().flatten()));
                    assert!(facing(&mesh).iter().all(|&area| area > 0.0));
                    assert_eq!(mesh.bounds_max[2], 12.0);
                    let bytes = mesh.vertices.len() * size_of::<WaterVertex>()
                        + mesh.indices.len() * size_of::<u32>();
                    assert!(quads(body, sizes.spacing) * QUAD_BYTES >= bytes as u64);
                }
                let world = PhysicsWorld::new(colliders, 0).expect("ice");
                let filter = QueryFilter::new(Group::World.mask());
                for (x, z) in [(-11.5, 0.1), (0.1, 11.5), (0.5, -1.1), (-1.8, 2.2), (-1.8, 1.5)] {
                    let start = glam::Vec3::new(x, 5.0, z);
                    let hit = world.cast_ray(start, glam::Vec3::NEG_Y, 10.0, &filter).expect("sheet");
                    let (height, _) = body.shape.column(x, z).expect("river");
                    assert!((hit.point.y - height).abs() < 0.001, "({x}, {z}) {drop} m drop");
                }
            }
        }
    }

    /// A lake's mesh covers its outline grown by its margin and nothing else, every triangle facing up within
    /// one of the grid's squares, its UV its place and its height the lake's, each vertex once.
    #[test]
    fn a_lake_is_its_grown_outline_cut_by_the_grid_facing_up() {
        for margin in [0.0, 1.0, 2.5] {
            let mesh = cook(&lake(&ELL, 1.5, margin), WaterGround::NONE, SIZES).expect("cooks");
            let grown = grow(&ELL, margin);
            let faces = facing(&mesh);
            assert!(faces.iter().all(|&twice| twice > 0.0), "every triangle faces up");
            let covered: f64 = faces.iter().sum();
            assert!((covered - twice_area(&grown)).abs() < 1e-3, "{covered} against {}", twice_area(&grown));
            if margin == 0.0 {
                assert!((covered - 128.0).abs() < 1e-6, "the L itself: {covered}");
            }
            let points: Vec<[f64; 2]> = grown.iter().map(|point| point.map(f64::from)).collect();
            for triangle in mesh.indices.chunks(3) {
                let corners = [0, 1, 2].map(|k| mesh.vertices[triangle[k] as usize].position);
                let middle = [0, 2].map(|axis| corners.iter().map(|c| f64::from(c[axis])).sum::<f64>() / 3.0);
                assert!(inside(&points, middle), "{middle:?} is in the grown outline");
                let square = middle.map(|value| (value / 2.0).floor() * 2.0);
                for corner in corners {
                    for (axis, at) in [(0, corner[0]), (1, corner[2])] {
                        let at = f64::from(at);
                        assert!(
                            square[axis] <= at && at <= square[axis] + 2.0,
                            "{corner:?} within its square"
                        );
                    }
                }
            }
            let mut places = BTreeMap::new();
            for vertex in &mesh.vertices {
                assert_eq!(vertex.position[1], 1.5);
                assert_eq!(vertex.uv, [vertex.position[0], vertex.position[2]]);
                let place = [vertex.position[0].to_bits(), vertex.position[2].to_bits()];
                assert!(places.insert(place, ()).is_none(), "each place once");
            }
            assert_eq!(mesh.bounds_min[1], 1.5);
            WaterMesh::read(&mesh.to_cooked().expect("writes")).expect("reads back");

            // No T-junction: every edge inside is two triangles', and those only one's run round the grown outline,
            // as long as it. A vertex partway along another triangle's edge would leave that edge one triangle's.
            let mut edges: BTreeMap<(u32, u32), u32> = BTreeMap::new();
            for triangle in mesh.indices.chunks(3) {
                for k in 0..3 {
                    let (a, b) = (triangle[k], triangle[(k + 1) % 3]);
                    *edges.entry((a.min(b), a.max(b))).or_default() += 1;
                }
            }
            assert!(edges.values().all(|&count| count <= 2), "no edge is three triangles'");
            let length = |(a, b): (u32, u32)| {
                let [a, b] = [a, b].map(|index| mesh.vertices[index as usize].position.map(f64::from));
                ((b[0] - a[0]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
            };
            let open: f64 =
                edges.iter().filter(|(_, count)| **count == 1).map(|(&edge, _)| length(edge)).sum();
            let perimeter: f64 = (0..grown.len())
                .map(|k| {
                    let (a, b) = (grown[k].map(f64::from), grown[(k + 1) % grown.len()].map(f64::from));
                    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
                })
                .sum();
            assert!(
                (open - perimeter).abs() < 1e-3,
                "edges of one triangle: {open} m against {perimeter} m round"
            );
        }
        // Either way round, the same mesh.
        let backwards: Vec<[f32; 2]> = ELL.iter().rev().copied().collect();
        let one = cook(&lake(&ELL, 1.5, 1.0), WaterGround::NONE, SIZES).expect("cooks");
        let other = cook(&lake(&backwards, 1.5, 1.0), WaterGround::NONE, SIZES).expect("cooks");
        assert_eq!(one.vertices, other.vertices);
        assert_eq!(one.indices, other.indices, "and the same triangles, wound the same way");
    }

    /// A T whose bar's lower edge lies in one line either side of its stem has no edge along another's middle: the
    /// stem's corners stay corners of the bar's triangles beside them, so waves open no crack across its mouth.
    #[test]
    fn a_lakes_corners_in_line_across_its_water_leave_no_crack() {
        const TEE: [[f32; 2]; 8] = [
            [3.0, -5.0],
            [7.0, -5.0],
            [7.0, 0.0],
            [10.0, 0.0],
            [10.0, 4.0],
            [0.0, 4.0],
            [0.0, 0.0],
            [3.0, 0.0],
        ];
        for (margin, perimeter) in [(0.0, 38.0), (0.5, 42.0)] {
            let mesh = cook(&lake(&TEE, 1.5, margin), WaterGround::NONE, SIZES).expect("cooks");
            let mut edges: BTreeMap<(u32, u32), u32> = BTreeMap::new();
            for triangle in mesh.indices.chunks(3) {
                for k in 0..3 {
                    let (a, b) = (triangle[k], triangle[(k + 1) % 3]);
                    *edges.entry((a.min(b), a.max(b))).or_default() += 1;
                }
            }
            // Only the outline's edges are one triangle's.
            let open: f64 = (edges.iter().filter(|(_, count)| **count == 1))
                .map(|(&(a, b), _)| {
                    let [a, b] = [a, b].map(|index| mesh.vertices[index as usize].position.map(f64::from));
                    ((b[0] - a[0]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
                })
                .sum();
            assert!((open - perimeter).abs() < 1e-3, "margin {margin}: {open} m against {perimeter} m round");
        }
    }

    /// A U whose arms stand 2 m apart, grown by more than half that, meets itself: refused by its margin.
    #[test]
    fn a_lake_grown_into_itself_is_refused_by_its_margin() {
        let you = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [6.0, 10.0],
            [6.0, 2.0],
            [4.0, 2.0],
            [4.0, 10.0],
            [0.0, 10.0],
        ];
        assert!(cook(&lake(&you, 0.0, 0.5), WaterGround::NONE, SIZES).is_ok());
        let (field, problem) = cook(&lake(&you, 0.0, 1.5), WaterGround::NONE, SIZES).expect_err("refused");
        assert_eq!(field, "shore_margin");
        assert!(problem.contains("meets itself"), "{problem}");
    }

    /// A river's ribbon: rows across it down its length, its UV's v the metres downstream (from minus its margin
    /// to its length and its margin) and its u the metres across (left negative), every triangle facing up, each
    /// row's middle downstream of the last's along the current.
    #[test]
    fn a_rivers_ribbon_runs_its_uv_with_its_flow() {
        let body = race();
        let mesh = cook(&body, WaterGround::NONE, SIZES).expect("cooks");
        assert!(facing(&mesh).iter().all(|&twice| twice > 0.0), "every triangle faces up");
        let row = 5; // ceil((6 + 2) / 2) columns
        assert_eq!(mesh.vertices.len() % row, 0);
        let rows: Vec<&[WaterVertex]> = mesh.vertices.chunks(row).collect();
        assert_eq!(rows[0][0].uv, [-3.0, -1.0], "half the first width and the margin, a margin upstream");
        assert_eq!(rows[rows.len() - 1][row - 1].uv, [4.0, 41.0]);
        assert_eq!((rows[0][0].position[1], rows[rows.len() - 1][0].position[1]), (2.0, 1.0));
        for pair in rows.windows(2) {
            assert!(pair[1][0].uv[1] > pair[0][0].uv[1], "v grows downstream");
            let (here, next) = (pair[0][row / 2].position, pair[1][row / 2].position);
            let between = [(here[0] + next[0]) * 0.5, (here[2] + next[2]) * 0.5];
            if let Some((_, flow)) = body.shape.column(between[0], between[1]) {
                let way = [next[0] - here[0], next[2] - here[2]];
                assert!(way[0] * flow[0] + way[1] * flow[1] > 0.0, "with the current at {between:?}");
            }
        }
        for vertices in &rows {
            assert!(vertices.iter().all(|vertex| vertex.uv[1] == vertices[0].uv[1]), "a row is one v");
            assert!(vertices.windows(2).all(|pair| pair[1].uv[0] > pair[0].uv[0]), "u grows across");
            assert_eq!(vertices[row / 2].uv[0], 0.0, "the middle");
        }
        // On the first stretch, running +X, left is -Z.
        let first = rows[2];
        assert!(first[0].position[2] < first[row - 1].position[2] && first[0].uv[0] < 0.0);
    }

    /// The nature river's fall, along +X then turned `turn` (its cosine and sine) about up: 30 m of level reach 4 m up
    /// and 8 m wide, a drop of 4 m over 2.683 m across the ground (56°), and 27.3 m of pool 10 m wide.
    fn falls_race(turn: [f32; 2]) -> WaterBody {
        steep_race(turn, 2.683)
    }

    /// [`falls_race`] with its 4 m drop over `across` metres of ground.
    fn steep_race(turn: [f32; 2], across: f32) -> WaterBody {
        let [c, s] = turn;
        let at = |x: f32, y: f32| [x * c, y, x * s];
        river(
            &[
                (at(0.0, 4.0), 8.0, 3.0),
                (at(30.0, 4.0), 8.0, 3.0),
                (at(30.0 + across, 0.0), 10.0, 2.0),
                (at(60.0, 0.0), 10.0, 1.2),
            ],
            1.0,
        )
    }

    /// A fall of 4 m over `across` metres of ground along +X from (30, 4, 0), its 30 m reach above coming in turned
    /// `lip` degrees about up and its 30 m pool going on turned `foot` degrees, 8 m wide above and 10 m below.
    fn bent_race(across: f32, lip: f32, foot: f32) -> WaterBody {
        let (lip, foot) = (lip.to_radians(), foot.to_radians());
        river(
            &[
                ([30.0 - 30.0 * lip.cos(), 4.0, -30.0 * lip.sin()], 8.0, 3.0),
                ([30.0, 4.0, 0.0], 8.0, 3.0),
                ([30.0 + across, 0.0, 0.0], 10.0, 2.0),
                ([30.0 + across + 30.0 * foot.cos(), 0.0, 30.0 * foot.sin()], 10.0, 1.2),
            ],
            1.0,
        )
    }

    /// The distance from `p` to the segment from `a` to `b`.
    fn off_segment(p: [f64; 3], a: [f64; 3], b: [f64; 3]) -> f64 {
        let (ab, ap) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [p[0] - a[0], p[1] - a[1], p[2] - a[2]]);
        let t = (dot(ap, ab) / dot(ab, ab)).clamp(0.0, 1.0);
        magnitude(along3(ap, ab, -t))
    }

    /// The middle of each row of `mesh`, a ribbon `row` vertices across, and its `v`.
    fn middles(mesh: &WaterMesh, row: usize) -> Vec<([f64; 3], f32)> {
        mesh.vertices
            .chunks(row)
            .map(|vertices| {
                let (left, right) = (vertices[0].position, vertices[row - 1].position);
                (
                    std::array::from_fn(|axis| 0.5 * (f64::from(left[axis]) + f64::from(right[axis]))),
                    vertices[0].uv[1],
                )
            })
            .collect()
    }

    /// A fall's sheet curves (M6 H8b): the reach above stands level to the brink, where the simulation's and the
    /// twin's water stands (within 2 cm of [`WaterShape::column`] at the lip and up to a metre above it); past the lip
    /// its rows leave along the reach, shallower than the straight line, are thrown out in front of that line and
    /// come to the foot, which the last of them stands on, steeper than it; every row within `FALL_STRAY` of the
    /// river's own points, a fall's step apart along the water over the fall and 2 m either side, its `v` the curve's
    /// length as a share of the ground's metres from lip to foot, meeting the ribbon either side as it was. On both
    /// cooks, turned or not, every triangle faces up, and the fall adds a few hundred vertices to the ribbon.
    #[test]
    fn a_falls_sheet_curves_over_its_lip_and_stands_in_front_of_its_line() {
        for (turn, spacing) in
            [([1.0, 0.0], 2.0), ([0.866_025_4, 0.5], 2.0), ([1.0, 0.0], 4.0), ([0.866_025_4, 0.5], 4.0)]
        {
            let row = (12.0 / spacing) as usize + 1; // (10 + 2) / spacing columns
            let body = falls_race(turn);
            let mesh = cook(&body, WaterGround::NONE, Sizes { spacing, texel: 1.0 }).expect("cooks");
            assert!(facing(&mesh).iter().all(|&twice| twice > 0.0), "every triangle faces up");
            let rows = middles(&mesh, row);
            let WaterShape::River { points } = &body.shape else { unreachable!() };
            let place = |index: usize| points[index].at.map(f64::from);
            let (above, lip, foot, below) = (place(0), place(1), place(2), place(3));
            let (lip_v, foot_v) = (30.0f32, 30.0 + 2.683f32);
            let fine = fall_step(f64::from(spacing));
            let down = [foot[0] - lip[0], foot[1] - lip[1], foot[2] - lip[2]];
            let line_slope = -down[1] / down[0].hypot(down[2]);
            let out = {
                let flat = down[0].hypot(down[2]);
                let length = magnitude(down);
                [down[0] / flat * -down[1] / length, flat / length, down[2] / flat * -down[1] / length]
            };
            let mut moved = 0;
            let mut rate: Option<f64> = None;
            for pair in rows.windows(2) {
                let ((here, v), (next, next_v)) = (pair[0], pair[1]);
                let rise = next[1] - here[1];
                let run = (next[0] - here[0]).hypot(next[2] - here[2]);
                let step = magnitude([next[0] - here[0], rise, next[2] - here[2]]);
                if v >= lip_v - 2.0 && next_v <= foot_v + 2.0 {
                    assert!(step <= fine * 1.2, "{spacing} m cook: a {step} m step at v {v}");
                }
                let stray = off_segment(next, above, lip)
                    .min(off_segment(next, lip, foot))
                    .min(off_segment(next, foot, below));
                assert!(
                    stray <= FALL_STRAY || !(0.0..=60.0).contains(&next_v),
                    "{stray} m off the line at v {next_v}"
                );
                // Level to the brink, where the twin stands.
                if (lip_v - 1.0..=lip_v).contains(&next_v) {
                    let (twin, _) =
                        body.shape.column(next[0] as f32, next[2] as f32).expect("over the river");
                    assert!(
                        (next[1] - f64::from(twin)).abs() <= 0.02,
                        "{} under the twin at v {next_v}",
                        f64::from(twin) - next[1]
                    );
                }
                if v >= lip_v && next_v <= foot_v {
                    moved += 1;
                    if v == lip_v {
                        assert!(-rise / run < line_slope, "the sheet leaves the lip shallower than its line");
                    }
                    if next_v == foot_v {
                        assert!(-rise / run > line_slope, "the sheet meets its foot steeper than its line");
                    }
                    // In front of the straight line, never behind it.
                    let ahead = dot([next[0] - lip[0], next[1] - lip[1], next[2] - lip[2]], out);
                    assert!(ahead >= -1e-4, "behind the line by {ahead} m at v {next_v}");
                    // Its v runs with the curve's length.
                    let per = f64::from(next_v - v) / step;
                    if let Some(rate) = rate {
                        assert!(
                            (per - rate).abs() <= 1e-3 * rate,
                            "v by {per} a metre, not {rate}, at v {next_v}"
                        );
                    }
                    rate = Some(per);
                }
            }
            assert!(moved >= (4.0 / fine) as usize, "{moved} rows on the curve");
            let rate = rate.expect("a curve");
            assert!((0.5..=0.56).contains(&rate), "the ground's share of the curve: {rate}");
            let (foot_row, _) = rows.iter().find(|(_, v)| *v == foot_v).expect("the foot's row");
            assert!(magnitude(along3(*foot_row, foot, -1.0)) < 1e-4);
            let first_fine = rows.iter().position(|(_, v)| *v > lip_v - 2.0).expect("the reach");
            assert_eq!(rows[first_fine - 1].1, lip_v - 2.0, "the fine reach starts on a row");
            // A ribbon cut alike with no fall: its rows a few hundred vertices fewer.
            let coarse = (32.683 / spacing).ceil() as usize + ((60.0 - 32.683) / spacing).ceil() as usize + 3;
            let extra = mesh.vertices.len() - coarse * row;
            assert!(extra < 400, "the fall adds {extra} vertices");
        }
    }

    /// However steep a fall, up to nearly sheer (M6 H8b's review), its sheet moves on downstream and never folds back
    /// under itself: on both cooks, turned, every triangle faces up, every row stands farther down the river than the
    /// one before, every vertex is a number, and the mesh reads back.
    #[test]
    fn a_steep_falls_sheet_never_folds_back_under_itself() {
        for degrees in [56.0f32, 65.0, 70.0, 76.0, 80.0, 83.0, 86.0, 89.0] {
            let across = 4.0 / degrees.to_radians().tan();
            for spacing in [2.0, 4.0] {
                let turn = [0.866_025_4f32, 0.5];
                let body = steep_race(turn, across);
                let mesh = cook(&body, WaterGround::NONE, Sizes { spacing, texel: 1.0 }).expect("cooks");
                assert!(
                    mesh.vertices.iter().all(|vertex| vertex
                        .position
                        .iter()
                        .chain(&vertex.uv)
                        .all(|value| value.is_finite())),
                    "{degrees}°: a vertex that isn't a number"
                );
                assert!(
                    facing(&mesh).iter().all(|&twice| twice > 0.0),
                    "{degrees}°, {spacing} m: a triangle faces down"
                );
                let rows = middles(&mesh, (12.0 / spacing) as usize + 1);
                let way = [f64::from(turn[0]), 0.0, f64::from(turn[1])];
                for pair in rows.windows(2) {
                    let ((here, _), (next, v)) = (pair[0], pair[1]);
                    let on = dot([next[0] - here[0], 0.0, next[2] - here[2]], way);
                    assert!(on > 0.0, "{degrees}°, {spacing} m: the sheet goes back {on} m at v {v}");
                }
                WaterMesh::read(&mesh.to_cooked().expect("writes")).expect("reads back");
            }
        }
        // A river that turns at the fall's lip or its foot (round 2's review): the turned joints' rows, mitred, and
        // the sheet's rows beside them never cross, either way about, at whatever turn the river's own room check
        // lets through.
        let (mut cooked, mut down) = (0, Vec::new());
        for degrees in [56.0f32, 65.0, 70.0, 76.0, 83.0, 89.0] {
            let across = 4.0 / degrees.to_radians().tan();
            for (lip, foot) in [0.0f32, 10.0, -10.0, 30.0, -30.0, 60.0, -60.0]
                .into_iter()
                .flat_map(|turn| [(turn, 0.0), (0.0, turn), (turn, turn), (turn, -turn)])
            {
                for spacing in [2.0, 4.0] {
                    let Ok(mesh) =
                        cook(&bent_race(across, lip, foot), WaterGround::NONE, Sizes { spacing, texel: 1.0 })
                    else {
                        continue;
                    };
                    cooked += 1;
                    assert!(
                        mesh.vertices.iter().all(|vertex| vertex
                            .position
                            .iter()
                            .chain(&vertex.uv)
                            .all(|value| value.is_finite())),
                        "{degrees}°, lip {lip}°, foot {foot}°, {spacing} m: a vertex that isn't a number"
                    );
                    let worst = facing(&mesh).into_iter().fold(f64::INFINITY, f64::min);
                    if worst <= 0.0 {
                        down.push(format!("{degrees}°, lip {lip}°, foot {foot}°, {spacing} m: {worst:.4}"));
                    }
                    WaterMesh::read(&mesh.to_cooked().expect("writes")).expect("reads back");
                }
            }
        }
        assert!(down.is_empty(), "a triangle faces down at {down:#?}");
        assert!(cooked > 100, "most of the turned falls cook: {cooked}");
    }

    /// A fall turned in plan at its lip leaves it along the reach above, level, as an unturned one does (H8b's owed
    /// item: it left in the line's own upright plane, so at the turn's slope and along the line's way, rising over the
    /// brink): its curve's way at the lip is the reach's to a thousandth, turned either way, and its mesh cooks with
    /// every triangle facing up on both cooks; a river whose points lie a hair off one line throws its sheet in the
    /// line's plane, as it did.
    #[test]
    fn a_fall_turned_at_its_lip_leaves_it_along_the_reach_above() {
        for degrees in [10.0f32, 20.0, 30.0, -30.0] {
            let body = bent_race(2.683, degrees, 0.0);
            let WaterShape::River { points } = &body.shape else { unreachable!() };
            let falls = falls(points, &stretches(points));
            let curve = falls[0].curve.as_ref().expect("a curve");
            let w = 1e-4;
            let at = curve.at(w, f64::INFINITY);
            let way = [(at[0] - curve.lip[0]) / w, (at[1] - curve.lip[1]) / w, (at[2] - curve.lip[2]) / w];
            let way = way.map(|value| value / magnitude(way));
            let reach = [f64::from(degrees.to_radians().cos()), 0.0, f64::from(degrees.to_radians().sin())];
            let off = magnitude(along3(way, reach, -1.0));
            assert!(off < 1e-3, "{degrees}°: the sheet leaves {off} off the reach's way, {way:?}");
            for spacing in [2.0, 4.0] {
                let mesh = cook(&body, WaterGround::NONE, Sizes { spacing, texel: 1.0 }).expect("cooks");
                let worst = facing(&mesh).into_iter().fold(f64::INFINITY, f64::min);
                assert!(worst > 0.0, "{degrees}°, {spacing} m: a triangle faces down");
            }
        }
        // Turned a hair at the lip: in the line's upright plane, as before.
        let body = bent_race(2.683, 0.01, 0.0);
        let WaterShape::River { points } = &body.shape else { unreachable!() };
        let curve = falls(points, &stretches(points)).remove(0).curve.expect("a curve");
        let across = curve.out[0] * curve.down[2] - curve.out[2] * curve.down[0];
        assert!(across.abs() < 1e-12, "{:?} leans aside of {:?}", curve.out, curve.down);
    }

    /// A fall turned at its lip more than its short run of ground allows is refused at the lip, by a message that names
    /// the fall, the turn, the most one end may take and where to turn instead (M6 H8b's review); turned at its foot,
    /// likewise; turned at both ends to one side, by one naming both turns; and turned a few metres above the lip, the
    /// same fall draws.
    #[test]
    fn a_turned_falls_refusal_says_where_to_turn_instead() {
        // 4 m down at 83°, 0.49 m of ground, 8 m wide into a 10 m pool with a 1 m margin: one end may take 9°.
        let across = 4.0 / 83.0f32.to_radians().tan();
        let (field, problem) =
            cook(&bent_race(across, 10.0, 0.0), WaterGround::NONE, SIZES).expect_err("refused");
        assert_eq!(field, "shape.points[1]");
        assert_eq!(
            problem,
            "the river turns 10° at this fall's lip, more than a fall this steep and this wide allows (at most 9° at \
             one end); turn it a few metres above the lip instead"
        );
        let (field, problem) =
            cook(&bent_race(across, 0.0, -10.0), WaterGround::NONE, SIZES).expect_err("refused");
        assert_eq!(field, "shape.points[2]");
        assert!(
            problem.contains("at this fall's foot") && problem.contains("below the foot instead"),
            "{problem}"
        );
        // Turned 6° at both ends, each within its 9°: an S draws, but both to one side fold one bank past the ground
        // between them, and the refusal names both turns.
        let refused: Vec<_> = [6.0, -6.0]
            .into_iter()
            .filter_map(|foot| cook(&bent_race(across, 6.0, foot), WaterGround::NONE, SIZES).err())
            .collect();
        assert_eq!(refused.len(), 1, "one way an S, the other a bend to one side: {refused:?}");
        assert!(
            refused[0].1.starts_with("the river turns 6° at this fall's lip and 6° at its foot, to one side"),
            "{refused:?}"
        );
        // Turned 10° 30 m above the lip instead, over a run of ground: it draws.
        let above = river(
            &[
                ([30.0 - 30.0 * 10f32.to_radians().cos(), 4.0, -30.0 * 10f32.to_radians().sin()], 8.0, 3.0),
                ([25.0, 4.0, 0.0], 8.0, 3.0),
                ([30.0, 4.0, 0.0], 8.0, 3.0),
                ([30.0 + across, 0.0, 0.0], 10.0, 2.0),
                ([60.0 + across, 0.0, 0.0], 10.0, 1.2),
            ],
            1.0,
        );
        assert!(cook(&above, WaterGround::NONE, SIZES).is_ok());
    }

    /// A ribbon with no fall keeps its cuts.
    #[test]
    fn a_river_with_no_fall_is_cut_as_it_was() {
        let mesh = cook(&race(), WaterGround::NONE, SIZES).expect("cooks");
        assert_eq!(mesh.vertices.len(), 19 * 5, "its rows as before M6 H8b");
    }

    /// A river that turns back on itself, or so tightly for its width that its inner bank folds over the stretch
    /// beside it, is refused at that point.
    #[test]
    fn a_river_that_folds_or_turns_back_is_refused_at_its_point() {
        let back =
            river(&[([0.0; 3], 4.0, 1.0), ([20.0, 0.0, 0.0], 4.0, 1.0), ([10.0, 0.0, 0.0], 4.0, 1.0)], 1.0);
        let (field, problem) = cook(&back, WaterGround::NONE, SIZES).expect_err("refused");
        assert_eq!(field, "shape.points[1]");
        assert!(problem.contains("turns back"), "{problem}");

        let tight =
            river(&[([0.0; 3], 4.0, 1.0), ([20.0, 0.0, 0.0], 4.0, 1.0), ([0.0, 0.0, 3.5], 4.0, 1.0)], 1.0);
        let (field, problem) = cook(&tight, WaterGround::NONE, SIZES).expect_err("refused");
        assert_eq!(field, "shape.points[1]");
        assert!(problem.contains("folds back"), "{problem}");
        // Eased, the same turn draws.
        let eased =
            river(&[([0.0; 3], 4.0, 1.0), ([20.0, 0.0, 0.0], 4.0, 1.0), ([10.0, 0.0, 20.0], 4.0, 1.0)], 1.0);
        assert!(cook(&eased, WaterGround::NONE, SIZES).is_ok());

        // A horseshoe whose two arms' banks meet, 12 m apart and each 6 m to its bank.
        let shoe = [([0.0; 3], 10.0, 1.0), ([30.0, 0.0, 0.0], 10.0, 1.0)];
        let shoe =
            river(&[shoe[0], shoe[1], ([30.0, 0.0, 12.0], 10.0, 1.0), ([0.0, 0.0, 12.0], 10.0, 1.0)], 1.0);
        let (field, problem) = cook(&shoe, WaterGround::NONE, SIZES).expect_err("refused");
        assert_eq!(field, "shape.points[2]");
        assert!(problem.contains("from point 0"), "{problem}");

        // An S's two bends fold onto opposite banks, so a stretch shorter than their folds together draws.
        let ess = [([0.0; 3], 10.0, 1.0), ([10.0, 0.0, 0.0], 10.0, 1.0), ([13.0, 0.0, 3.0], 10.0, 1.0)];
        let ess = river(&[ess[0], ess[1], ess[2], ([23.0, 0.0, 3.0], 10.0, 1.0)], 1.0);
        let mesh = cook(&ess, WaterGround::NONE, SIZES).expect("an S draws");
        assert!(facing(&mesh).iter().all(|&twice| twice > 0.0), "every triangle faces up");
    }

    fn texel(info: &ArchivedInfoTexture, at: [f32; 2]) -> [f32; 4] {
        let texel = info.texel.to_native();
        let [i, j] = [0, 1].map(|axis| ((at[axis] - info.origin[axis].to_native()) / texel).floor() as u32);
        info.texel(i, j)
    }

    /// The info texture: R the depth to the colliders' bed under the surface (on land less how far it stands over it),
    /// G the signed distance to the shore, B and A the current, each texel at its centre.
    #[test]
    fn the_info_texture_holds_the_bed_the_shore_and_the_flow() {
        let ground = bed_and_bank();
        let pond = lake(&[[0.0, 0.0], [16.0, 0.0], [16.0, 16.0], [0.0, 16.0]], 1.0, 1.0);
        let bytes = cook(&pond, WaterGround::of(&ground), SIZES).expect("cooks").to_cooked().expect("writes");
        let mesh = WaterMesh::read(&bytes).expect("reads");
        let info = &mesh.info;
        let texel_size = info.texel.to_native();
        assert_eq!(texel_size, 1.0);
        assert!(info.origin.iter().all(|value| value.to_native() % texel_size == 0.0), "on the texel grid");
        assert_eq!(info.flow_scale.to_native(), 0.0, "a lake is still");
        let (width, height) = (info.width.to_native(), info.height.to_native());
        let mut wet = 0;
        for j in 0..height {
            for i in 0..width {
                let centre = [i, j].map(|k| k as f32 + 0.5);
                let [x, z] = [0, 1].map(|axis| info.origin[axis].to_native() + centre[axis] * texel_size);
                let [depth, shore, along, across] = info.texel(i, j);
                assert_eq!([along, across], [0.0; 2]);
                let expected = pond.shape.column(x, z).and_then(|(surface, _)| {
                    let (bed, _) = ground.under(x, z, surface);
                    bed.filter(|&bed| bed < f64::from(surface)).map(|bed| (f64::from(surface) - bed) as f32)
                });
                // The bank beside it stands 2 m over the water.
                let bank = if x < 8.0 { 0.0 } else { -2.0 };
                assert_eq!(depth, expected.unwrap_or(bank), "the depth at ({x}, {z})");
                assert_eq!(shore > 0.0, expected.is_some(), "the shore's side at ({x}, {z})");
                wet += usize::from(expected.is_some());
            }
        }
        assert_eq!(wet, 8 * 16, "west of the bank");
        assert_eq!(texel(info, [4.5, 8.5])[0], 2.0, "2 m deep");
        let shore = |x: f32| texel(info, [x, 8.5])[1];
        for (x, to_bank) in [(4.5, 3.5), (0.5, 0.5), (10.5, -2.5)] {
            assert!((shore(x) - to_bank).abs() < 0.002, "the bank is {to_bank} m from {x}: {}", shore(x));
        }

        // With no colliders, no floor anywhere: as deep as R says.
        let mesh = cook(&pond, WaterGround::NONE, SIZES).expect("cooks");
        let bytes = mesh.to_cooked().expect("writes");
        let info = &WaterMesh::read(&bytes).expect("reads").info;
        assert_eq!(texel(info, [12.5, 8.5])[0], MAX_DEPTH);

        // A river's current, metres a second.
        let body = race();
        let bytes = cook(&body, WaterGround::NONE, SIZES).expect("cooks").to_cooked().expect("writes");
        let info = &WaterMesh::read(&bytes).expect("reads").info;
        assert_eq!(info.flow_scale.to_native(), 2.0);
        for at in [[10.5, 0.5], [20.5, 12.5], [-0.5, 0.5]] {
            let [_, _, along, across] = texel(info, at);
            let (_, flow) = body.shape.column(at[0], at[1]).unwrap_or_else(|| {
                // Off the water: the nearest wet texel's, which a texel downstream holds.
                body.shape.column(at[0] + 1.0, at[1]).expect("by the water")
            });
            for (read, flow) in [(along, flow[0]), (across, flow[1])] {
                assert!((read - flow).abs() <= 0.001, "{at:?}: {read} against {flow}");
            }
        }
    }

    /// The shore is the true waterline whatever way it runs across the texels (M6 H8a): a bank 1 in 8 crossing a pond at
    /// any angle leaves every texel's distance within 0.1 m of the straight line's, the same whichever way it is turned,
    /// on the desktops' texels and the phones'; and the bytes are the same cooked alone or beside other cooks.
    #[test]
    fn a_slanting_banks_shore_is_its_true_line_at_any_angle() {
        let pond = lake(&[[-30.0, -30.0], [30.0, -30.0], [30.0, 30.0], [-30.0, 30.0]], 0.0, 1.0);
        let cooked = |degrees: f32, texel_size: f32| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            // Ground falling towards (cos, sin), level with the water on the line through (0.3, 0.2).
            let fall = |x: f32, z: f32| -((x - 0.3) * cos + (z - 0.2) * sin) / 8.0;
            let corner = |x: f32, z: f32| [x, fall(x, z), z];
            let (a, b, c, d) =
                (corner(-50.0, -50.0), corner(-50.0, 50.0), corner(50.0, 50.0), corner(50.0, -50.0));
            let ground = ColliderGround::new(&[[a, b, c], [a, c, d]]).expect("small");
            let mesh = cook(&pond, WaterGround::of(&ground), Sizes { spacing: 2.0, texel: texel_size });
            (mesh.expect("cooks").to_cooked().expect("writes"), sin, cos)
        };
        for texel_size in [1.0, 2.0] {
            for degrees in [0.0, 12.0, 30.0, 45.0, 77.0] {
                let (bytes, sin, cos) = cooked(degrees, texel_size);
                let info = &WaterMesh::read(&bytes).expect("reads").info;
                let mut most: f32 = 0.0;
                for j in 0..info.height.to_native() {
                    for i in 0..info.width.to_native() {
                        let [x, z] = [i, j].map(|k| (k as f32 + 0.5) * texel_size);
                        let (x, z) = (x + info.origin[0].to_native(), z + info.origin[1].to_native());
                        // Near the bank and clear of the pond's own edges.
                        let line = (x - 0.3) * cos + (z - 0.2) * sin;
                        if x.abs().max(z.abs()) < 30.0 - 10.0 && line.abs() < 8.0 {
                            most = most.max((info.texel(i, j)[1] - line).abs());
                        }
                    }
                }
                assert!(most < 0.1, "at {degrees}° on {texel_size} m texels: {most} m off the bank's line");
            }
        }
        let alone = cooked(30.0, 1.0).0;
        std::thread::scope(|scope| {
            let cooks: Vec<_> = (0..8).map(|_| scope.spawn(|| cooked(30.0, 1.0).0)).collect();
            for cook in cooks {
                assert_eq!(cook.join().expect("cooks")[..], alone[..], "the same bytes beside others");
            }
        });
    }

    #[test]
    fn water_checks_only_local_solids_and_checks_them_once() {
        use crate::zone::scatter::SOLID_TESTS;

        let solids: Vec<Vec<Triangle>> = (0..64)
            .map(|index| {
                let x = 2.0 + 16.0 * index as f32;
                rectangle([x, 2.0], [x + 2.0, 4.0], 2.0)
                    .into_iter()
                    .chain(rectangle([x, 2.0], [x + 2.0, 4.0], -2.0))
                    .collect()
            })
            .collect();
        let bed = rectangle([-20.0, -20.0], [20.0, 20.0], -1.0);
        let ground = ColliderGround::with_solids(&bed, &solids).unwrap();
        let water = WaterGround::of(&ground);
        SOLID_TESTS.set(0);
        assert_eq!(water.under(5.0, 3.0, 0.0), (Some(-1.0), false));
        assert_eq!(SOLID_TESTS.replace(0), 1);
        assert_eq!(water.under(3.0, 3.0, 0.0), (None, true));
        assert_eq!(SOLID_TESTS.replace(0), 1);
        assert_eq!(water.under(-3.0, 3.0, 0.0), (Some(-1.0), false));
        assert_eq!(SOLID_TESTS.get(), 0);
    }

    /// A rock standing on the bed through the surface is land: no depth there, and the shore's distance runs to
    /// it.
    #[test]
    fn a_rock_standing_through_the_surface_is_land() {
        let pond = lake(&[[0.0, 0.0], [16.0, 0.0], [16.0, 16.0], [0.0, 16.0]], 1.0, 1.0);
        let rock: Vec<Triangle> = rectangle([2.0, 2.0], [4.0, 4.0], 2.0)
            .into_iter()
            .chain(rectangle([2.0, 2.0], [4.0, 4.0], -2.0))
            .collect();
        let bed = rectangle([-50.0, -50.0], [8.0, 50.0], -1.0);
        let faces: Vec<Triangle> = bed
            .into_iter()
            .chain(rectangle([8.0, -50.0], [50.0, 50.0], 3.0))
            .chain(rock.iter().copied())
            .collect();
        let ground = ColliderGround::with_solids(&faces, &[rock]).expect("small");
        let bytes = cook(&pond, WaterGround::of(&ground), SIZES).expect("cooks").to_cooked().expect("writes");
        let info = &WaterMesh::read(&bytes).expect("reads").info;
        let [depth, shore, ..] = texel(info, [3.5, 3.5]);
        assert!(depth <= 0.0, "the rock is land: {depth}");
        assert!(shore < 0.0, "on the rock's side of the shore");
        let west = texel(info, [5.5, 3.5]);
        assert!((west[1] - 1.5).abs() < 0.05, "the rock's 1.5 m west: {}", west[1]);
        assert_eq!(west[0], 2.0, "beside it, the bed");
        // Without it as a solid, its top over the bed is a bridge: water under it.
        let bridge = ColliderGround::new(&faces).expect("small");
        let bytes = cook(&pond, WaterGround::of(&bridge), SIZES).expect("cooks").to_cooked().expect("writes");
        assert_eq!(
            texel(&WaterMesh::read(&bytes).expect("reads").info, [3.5, 3.5])[0],
            2.0,
            "the bed under it"
        );
    }

    /// A one-cell terrain under the 16 m pond: a bowl 3 m down at its middle rising over the surface at its
    /// corners, with a hole in one square.
    fn bowl() -> CookedTerrainField {
        use sapphire_zone::terrain::{CookedFieldCell, CookedTerrainField, hole_words};
        let side = 17u32;
        let heights = (0..side)
            .flat_map(|j| (0..side).map(move |i| (i, j)))
            .map(|(i, j)| {
                let metres = -3.0 + 0.05 * ((i as f64 - 8.0).powi(2) + (j as f64 - 8.0).powi(2));
                ((metres + 4.0) / 8.0 * 65535.0).round() as u16
            })
            .collect();
        let mut holes = vec![0u32; hole_words(side)];
        let square = (8 * (side - 1) + 12) as usize;
        holes[square / 32] |= 1 << (square % 32);
        let cell = CookedFieldCell { coord: [0, 0], heights, holes };
        CookedTerrainField { spacing: 1.0, side, height_min: -4.0, height_max: 4.0, cells: vec![cell] }
    }

    /// The bowl's ground at `(x, z)` worked from its samples alone: the square's triangle on the one diagonal,
    /// none over the hole or off it (M6 W13a's model of `CookedTerrainField::height_at`).
    fn bowl_at(field: &CookedTerrainField, x: f32, z: f32) -> Option<f64> {
        if !(0.0..=16.0).contains(&x) || !(0.0..=16.0).contains(&z) {
            return None;
        }
        let (i, j) = ((x.floor() as u32).min(15), (z.floor() as u32).min(15));
        if (i, j) == (12, 8) {
            return None;
        }
        let h = |di: u32, dj: u32| {
            let raw = field.cells[0].heights[((j + dj) * 17 + i + di) as usize];
            f64::from(sapphire_zone::terrain::metres(raw, -4.0, 4.0))
        };
        let (u, v) = (f64::from(x) - f64::from(i), f64::from(z) - f64::from(j));
        Some(if v >= u {
            h(0, 0) + v * (h(0, 1) - h(0, 0)) + u * (h(1, 1) - h(0, 1))
        } else {
            h(0, 0) + u * (h(1, 0) - h(0, 0)) + v * (h(1, 1) - h(1, 0))
        })
    }

    /// The bed over terrain (M6 W13a): each texel's depth is the surface's over the highest of the colliders'
    /// faces and the terrain under it, a face over the terrain winning, the terrain over the surface land, a
    /// rock land whatever is under it, and the hole as deep as no ground.
    #[test]
    fn a_body_over_terrain_reads_the_fields_depth_and_a_higher_face_wins() {
        let field = bowl();
        let pond = lake(&[[0.0, 0.0], [16.0, 0.0], [16.0, 16.0], [0.0, 16.0]], 1.0, 1.0);
        // A ledge 0.5 m under the surface along the west, over the bowl's floor, and a rock through the surface.
        let rock: Vec<Triangle> = rectangle([6.0, 2.0], [7.0, 3.0], 2.0)
            .into_iter()
            .chain(rectangle([6.0, 2.0], [7.0, 3.0], -3.5))
            .collect();
        let faces: Vec<Triangle> =
            rectangle([2.0, 4.0], [4.0, 12.0], 0.5).into_iter().chain(rock.iter().copied()).collect();
        let colliders = ColliderGround::with_solids(&faces, &[rock]).expect("small");
        let ground = WaterGround { colliders: Some(&colliders), terrain: Some(&field) };
        let bytes = cook(&pond, ground, SIZES).expect("cooks").to_cooked().expect("writes");
        let info = &WaterMesh::read(&bytes).expect("reads").info;
        let (mut ledge, mut bowl_floor, mut land) = (0, 0, 0);
        for j in 0..info.height.to_native() {
            for i in 0..info.width.to_native() {
                let [x, z] = [i, j].map(|k| k as f32 + 0.5).map(|at| at * info.texel.to_native());
                let [x, z] = [x + info.origin[0].to_native(), z + info.origin[1].to_native()];
                let [depth, ..] = info.texel(i, j);
                let Some((surface, _)) = pond.shape.column(x, z) else { continue };
                let surface = f64::from(surface);
                let in_rock = (6.0..=7.0).contains(&x) && (2.0..=3.0).contains(&z);
                let on_ledge = (2.0..=4.0).contains(&x) && (4.0..=12.0).contains(&z);
                let terrain = bowl_at(&field, x, z);
                let bed = [on_ledge.then_some(0.5), terrain.filter(|&height| height <= surface)]
                    .into_iter()
                    .flatten()
                    .fold(None, |bed: Option<f64>, height| Some(bed.map_or(height, |bed| bed.max(height))));
                let expected = if in_rock || (bed.is_none() && terrain.is_some()) {
                    0.0
                } else {
                    bed.map_or(MAX_DEPTH, |bed| (surface - bed) as f32)
                };
                // On land R is less than nothing: how far the ground stands over the water.
                assert!((depth.max(0.0) - expected).abs() <= 0.02, "({x}, {z}): {depth} against {expected}");
                ledge += usize::from(on_ledge && !in_rock && expected == 0.5);
                bowl_floor += usize::from(!on_ledge && terrain.is_some_and(|height| height < -1.0));
                land += usize::from(expected == 0.0);
            }
        }
        assert!(
            ledge > 10 && bowl_floor > 20 && land > 20,
            "{ledge} on the ledge, {bowl_floor} deep, {land} land"
        );
        assert_eq!(texel(info, [12.5, 8.5])[0], MAX_DEPTH, "the hole has no ground under it");
        assert!(texel(info, [6.5, 2.5])[0] <= 0.0, "the rock is land");
        // How much reads as deep: every wet texel with no ground, the hole's alone over the bowl.
        let deep = |info: &ArchivedInfoTexture| {
            let (width, height) = (info.width.to_native(), info.height.to_native());
            (0..height)
                .flat_map(|j| (0..width).map(move |i| (i, j)))
                .filter(|&(i, j)| info.texel(i, j)[0] == MAX_DEPTH)
                .count()
        };
        let bare = cook(&pond, WaterGround::NONE, SIZES).expect("cooks").to_cooked().expect("writes");
        let bare = deep(&WaterMesh::read(&bare).expect("reads").info);
        let on_terrain = cook(&pond, WaterGround { colliders: None, terrain: Some(&field) }, SIZES)
            .expect("cooks")
            .to_cooked()
            .expect("writes");
        assert_eq!((bare, deep(&WaterMesh::read(&on_terrain).expect("reads").info)), (256, 1));
    }

    /// Meijster's transform finds the same nearest distances as looking at every texel.
    #[test]
    fn the_distance_transform_is_exact() {
        let mut seed = 0x2545_f491_u64;
        for (width, height) in [(1, 1), (1, 7), (7, 1), (13, 9), (32, 17), (5, 40)] {
            let wet: Vec<bool> = (0..width * height)
                .map(|_| {
                    seed =
                        seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    (seed >> 33) % 5 < 2
                })
                .collect();
            for sites in [false, true] {
                let found = distances(&wet, sites, width, height);
                for (here, &found) in found.iter().enumerate() {
                    let (x, z) = ((here % width) as i64, (here / width) as i64);
                    let brute = (0..width * height)
                        .filter(|&other| wet[other] == sites)
                        .map(|other| {
                            let (ox, oz) = ((other % width) as i64, (other / width) as i64);
                            (x - ox) * (x - ox) + (z - oz) * (z - oz)
                        })
                        .min();
                    assert_eq!(found.map(|(squared, _)| squared), brute, "{width}×{height} at {here}");
                    if let Some((squared, site)) = found {
                        let (ox, oz) = ((site % width) as i64, (site / width) as i64);
                        assert_eq!(wet[site], sites);
                        assert_eq!((x - ox) * (x - ox) + (z - oz) * (z - oz), squared, "it names that site");
                    }
                }
            }
        }
    }

    #[test]
    fn waterfall_sections_must_fit_even_at_the_coarsest_spacing() {
        let fall =
            |height: f32| river(&[([0.0, height, 0.0], 1.0, 1.0), ([10.0, -height, 0.0], 1.0, 1.0)], 0.0);
        for cook in [Cook::Desktop, Cook::Mobile] {
            let error = sizes(&[fall(16_384.0)], cook).unwrap_err().to_string();
            assert!(error.contains("water[0].shape") && error.contains("65546"), "{error}");
            let small = sizes(&[fall(2.0)], cook).unwrap();
            assert_eq!(small[0].unwrap().spacing, spacing(cook));
        }
        let error = sizes(&[fall(10_000.0), fall(10_000.0)], Cook::Mobile).unwrap_err().to_string();
        assert!(error.contains("water") && error.contains("budget"), "{error}");
        // The waterfall is larger even at its minimum. Coarsen only the lake once the fall saturates.
        let wide = lake(&[[0.0, 0.0], [1500.0, 0.0], [1500.0, 1500.0], [0.0, 1500.0]], 0.0, 0.0);
        let mixed = sizes(&[fall(15_000.0), wide], Cook::Mobile).unwrap();
        assert_eq!(mixed[0].unwrap().spacing, 16.0, "one ordinary span along the fall");
        assert!(mixed[1].unwrap().spacing > 8.0);
    }

    /// A body too large for its squares or its texels doubles them; a zone past its info budget doubles its
    /// largest body's texel until it fits; the sea has no sizes.
    #[test]
    fn sizes_double_for_a_large_body_and_a_full_zone() {
        let wide = lake(&[[0.0, 0.0], [2000.0, 0.0], [2000.0, 2000.0], [0.0, 2000.0]], 0.0, 1.0);
        let sea = body("sea", WaterShape::Ocean { height: 0.0 }, 1.0);
        let small = Some(Sizes { spacing: 2.0, texel: 1.0 });
        assert_eq!(sizes(&[race(), sea.clone()], Cook::Desktop).unwrap(), [small, None]);
        assert_eq!(sizes(&[race()], Cook::Mobile).unwrap(), [Some(Sizes { spacing: 4.0, texel: 2.0 })]);
        let wide4 = Some(Sizes { spacing: 8.0, texel: 4.0 });
        assert_eq!(sizes(std::slice::from_ref(&wide), Cook::Desktop).unwrap(), [wide4]);
        // The phones' 1 MiB holds a 2 km square at 8 m texels, since a texel takes 8 bytes (M6 H8a).
        assert_eq!(
            sizes(std::slice::from_ref(&wide), Cook::Mobile).unwrap(),
            [Some(Sizes { spacing: 8.0, texel: 8.0 })]
        );
        // Sixteen of them pass the desktops' 12 MiB of meshes: each doubles its squares until they fit.
        let many = vec![wide.clone(); 16];
        let total: u64 = (sizes(&many, Cook::Desktop).unwrap().iter().zip(&many))
            .map(|(sizes, body)| quads(body, sizes.expect("a lake's").spacing) * QUAD_BYTES)
            .sum();
        assert!(total <= mesh_budget(Cook::Desktop), "{total}");
        assert!(
            sizes(&many, Cook::Desktop).unwrap().iter().all(|sizes| sizes.expect("a lake's").spacing == 16.0)
        );
        // Two of them pass the phones' 3 MiB of meshes and 1 MiB of texels: the first doubles its squares and its
        // texels, then the second, now the larger.
        let two = [wide.clone(), sea, wide];
        let wide8 = Some(Sizes { spacing: 16.0, texel: 8.0 });
        assert_eq!(sizes(&two, Cook::Mobile).unwrap(), [wide8, None, wide8]);
        assert_eq!(
            sizes(&two, Cook::Desktop).unwrap(),
            [wide4, None, wide4],
            "the desktops' 4 MiB holds both"
        );
        for cook in [Cook::Desktop, Cook::Mobile] {
            let sizes = sizes(&two, cook).unwrap();
            let total: u64 = (sizes.iter().zip(&two))
                .filter_map(|(sizes, body)| sizes.map(|sizes| rect(body, sizes.texel).texels() * TEXEL_BYTES))
                .sum();
            assert!(total <= info_budget(cook), "{total}");
            let mesh = super::cook(&two[0], WaterGround::NONE, sizes[0].expect("a lake's")).expect("cooks");
            assert!(mesh.indices.len() as u64 <= MAX_QUADS * 2 * 3 * 2, "{} indices", mesh.indices.len());
            assert!(mesh.info.width <= MAX_INFO_SIDE && mesh.info.height <= MAX_INFO_SIDE);
        }
    }

    /// The same body cooks to the same bytes every time, pinned: they're sums, products, quotients and roots of
    /// its values, never an order a hash or a thread chose. It moves when the cook's output does; bump
    /// [`WATER_COOKER`] with it.
    #[test]
    fn a_body_cooks_to_the_same_bytes_and_is_pinned() {
        let ground = bed_and_bank();
        let digest = |body: &WaterBody| {
            let bytes =
                cook(body, WaterGround::of(&ground), SIZES).expect("cooks").to_cooked().expect("writes");
            blake3::hash(&bytes).to_hex().to_string()
        };
        let pond = lake(&ELL, 1.5, 1.0);
        let falls = falls_race([0.866_025_4, 0.5]);
        for body in [&pond, &race(), &falls] {
            assert_eq!(digest(body), digest(body));
        }
        assert_eq!(
            digest(&falls),
            "64694c84725665afe694b1a568224a4c8f676fbeb1e43154e12c26161b090667",
            "the falls' bytes moved"
        );
        assert_eq!(
            digest(&pond),
            "8e830077db6ffbb764275b046d8505217fd91fd53b844d9dad5c94833c7a59ff",
            "the pond's bytes moved"
        );
        assert_eq!(
            digest(&race()),
            "5c297352c0abb80808d54a915bc0b542c4b24cb2dbdb0e567c0bd665aef43f4b",
            "the race's bytes moved"
        );
    }

    /// A surface's key holds its body's ID, which its bytes hold, the colliders' triangulation (G1b's rule for
    /// what stands on their triangles), and its sizes.
    #[test]
    fn a_surfaces_key_holds_its_id_the_triangulation_and_its_sizes() {
        let body = race();
        let sizes = sizes(std::slice::from_ref(&body), Cook::Desktop).unwrap()[0];
        let key = recipe(&body, sizes, None);
        assert_eq!(key, recipe_on(&body, sizes, crate::nav::TRIANGULATION, None));
        assert_ne!(
            key,
            recipe_on(&body, sizes, crate::nav::TRIANGULATION + 1, None),
            "a new triangulation recooks it"
        );
        let coarser = sizes.map(|sizes| Sizes { spacing: sizes.spacing * 2.0, ..sizes });
        assert_ne!(key, recipe(&body, coarser, None), "so do new sizes");
        let renamed = WaterBody { name: format!("{}_2", body.name), ..body.clone() };
        assert_ne!(key, recipe(&renamed, sizes, None), "a renamed body, or a second of its outline, recooks");
    }
    /// A beach of colliders falling 1 in 8 to the east from its waterline at x = 0, from x = −40 to 200 and z = −30
    /// to 30.
    fn beach() -> ColliderGround {
        let (west, east) = (-40.0_f32, 200.0_f32);
        let fall = |x: f32| -x / 8.0;
        let faces = [
            [[west, fall(west), -30.0], [west, fall(west), 30.0], [east, fall(east), 30.0]],
            [[west, fall(west), -30.0], [east, fall(east), 30.0], [east, fall(east), -30.0]],
        ];
        ColliderGround::new(&faces).expect("small")
    }

    #[test]
    fn distant_islands_contribute_the_same_band_as_separate_scans() {
        let island = |at: f32| [[at, -1.0, at], [at, -1.0, at + 16.0], [at + 16.0, -1.0, at]];
        let a = island(-100_000.0);
        let b = island(100_000.0);
        let both = ColliderGround::new(&[a, b]).unwrap();
        let west = ColliderGround::new(&[a]).unwrap();
        let east = ColliderGround::new(&[b]).unwrap();
        for cook in [Cook::Desktop, Cook::Mobile] {
            let scan = |ground| shallows(WaterGround::of(ground), 0.0, super::texel(cook)).unwrap();
            assert_eq!(scan(&both), (scan(&west).0, scan(&east).1));
        }
    }

    /// The sea's coast (M6 H2): no mesh, and a band over its shallows, the beach's shore distance negative on the
    /// sand and positive offshore, crossing zero at the waterline, out past where the bed is 8 m down, its ring
    /// land beside the sand and open sea elsewhere; a sea with no ground, no room, or land beside nothing but a gap
    /// with no floor (the ground's own edges, no coast), one texel of open sea; and its bytes pinned.
    #[test]
    fn the_seas_coast_holds_the_beachs_shore_distance() {
        let sea = body("bay", WaterShape::Ocean { height: 0.0 }, 2.0);
        let ground = beach();
        let room = info_budget(Cook::Desktop);
        let mesh = cook_sea(&sea, WaterGround::of(&ground), Cook::Desktop, room);
        let cooked = mesh.to_cooked().expect("writes");
        let read = WaterMesh::read(&cooked).expect("reads");
        assert!(read.vertices.is_empty() && read.indices.is_empty() && read.kind == ArchivedWaterKind::Ocean);
        let info = &read.info;
        assert_eq!(info.texel.to_native(), 1.0, "the desktop cook's texel");
        let shore = |x: f32| texel(info, [x, 0.5])[1];
        let depth = |x: f32| texel(info, [x, 0.5])[0];
        assert!((shore(-6.5) + 6.5).abs() < 0.05, "the sand: {}", shore(-6.5));
        assert!((depth(-6.5) + 6.5 / 8.0).abs() < 0.01, "how far it stands over the sea: {}", depth(-6.5));
        assert!(
            (shore(20.5) - 20.5).abs() < 0.05 && (depth(20.5) - 2.5625).abs() < 0.06,
            "offshore: {}",
            shore(20.5)
        );
        let crossing: Vec<f32> = (-3..3).map(|x| shore(x as f32 + 0.5)).collect();
        assert!(crossing.windows(2).all(|pair| pair[0] < pair[1]), "rising out to sea: {crossing:?}");
        assert!(crossing[2] < 0.0 && crossing[3] > 0.0, "zero crossed at the waterline: {crossing:?}");
        // Out past the 8 m shallows (x = 64) by the band's margin, and open sea round it.
        let far = info.origin[0].to_native() + info.width.to_native() as f32;
        assert!((64.0 + SEA_BAND_MARGIN as f32..64.0 + SEA_BAND_MARGIN as f32 + 8.0).contains(&far), "{far}");
        let (width, height) = (info.width.to_native(), info.height.to_native());
        for (i, j) in [(0, 0), (width - 1, height / 2), (width / 2, height - 1), (width / 2, 0)] {
            assert_eq!(info.texel(i, j), drawn::read(OPEN_SEA), "{i}, {j}");
        }
        assert_eq!(info.texel(0, height / 2), drawn::read(INLAND), "the ring beside the sand");
        assert_eq!(read.bounds_min[1].to_native(), 0.0, "bounded at its surface");

        let plateau = |west: f32, east: f32| {
            [
                [[west, 2.0, -30.0], [west, 2.0, 30.0], [east, 2.0, 30.0]],
                [[west, 2.0, -30.0], [east, 2.0, 30.0], [east, 2.0, -30.0]],
            ]
        };
        let islands =
            ColliderGround::new(&[plateau(-40.0, 0.0), plateau(40.0, 80.0)].concat()).expect("small");
        for mesh in [
            cook_sea(&sea, WaterGround::NONE, Cook::Desktop, room),
            cook_sea(&sea, WaterGround::of(&ground), Cook::Mobile, 64),
            cook_sea(&sea, WaterGround::of(&islands), Cook::Desktop, room),
        ] {
            assert_eq!(
                (mesh.info.width, mesh.info.height, mesh.info.texels.as_slice()),
                (1, 1, &[OPEN_SEA][..])
            );
        }
        let mobile = cook_sea(&sea, WaterGround::of(&ground), Cook::Mobile, info_budget(Cook::Mobile));
        assert_eq!(mobile.info.texel, 2.0, "the mobile cook's texel");
        assert_eq!(
            blake3::hash(&cooked).to_hex().to_string(),
            "cabd101b011d6f6fbdf82279421cb35cbb1238bbbe3d652d725273b6463c8652",
            "the coast's bytes moved"
        );
    }

    /// On a beach flatter than 1 in 30 (1 in 50 here, then a shelf down to 12 m), the band's landward ring is land,
    /// so its map, read as the grid and the twin read it, stands no breaker anywhere the floor is over the water,
    /// and the sea's waves give way whole there, so no swell stands through the sand: out to the band's edge,
    /// where the clamp reads the ring, and past it, where the map reads the ring's land, flat. An open-sea ring
    /// there read a few metres deep a texel inland, so a breaker bobbed under the sand.
    #[test]
    fn a_flat_beachs_coast_stands_no_breaker_on_its_sand() {
        use glam::Vec2;
        use sapphire_look::water::{ShoreMap, ShoreTrain};

        let sea = body("bay", WaterShape::Ocean { height: 0.0 }, 2.0);
        let quad = |west: f32, east: f32, fall: &dyn Fn(f32) -> f32| {
            [
                [[west, fall(west), -30.0], [west, fall(west), 30.0], [east, fall(east), 30.0]],
                [[west, fall(west), -30.0], [east, fall(east), 30.0], [east, fall(east), -30.0]],
            ]
        };
        let faces = [quad(-60.0, 100.0, &|x| -x / 50.0), quad(100.0, 140.0, &|x| -2.0 - (x - 100.0) / 4.0)];
        let ground = ColliderGround::new(&faces.concat()).expect("small");
        let mesh = cook_sea(&sea, WaterGround::of(&ground), Cook::Desktop, info_budget(Cook::Desktop));
        let info = &mesh.info;
        assert!(info.origin[0] < -12.0 && info.width > 3, "a band up the sand: {:?}", info.origin);
        let map = ShoreMap::new(info.origin, info.texel, (info.width, info.height), info.texels.clone())
            .expect("whole");
        let train = ShoreTrain { amplitude: 2.0, cycles: 649.0 };
        for step in 0..160 {
            // From well past the band's landward edge to a hair inland of the waterline at x = 0.
            let x = info.origin[0] - 10.0 + step as f32 * (10.0 - info.origin[0]) / 160.0;
            for z in [-20.0, -7.5, 0.0, 12.5, 20.0] {
                let at = map.at(Vec2::new(x, z));
                for time in [0.0, 1.3, 2.9, 4.4] {
                    let breaker = train.breaker(&at, time);
                    assert!(
                        breaker.amplitude == 0.0 && breaker.reach == 0.0 && breaker.envelope == 1.0,
                        "x {x}, z {z}: {at:?}, {breaker:?}"
                    );
                }
            }
        }
        // Rung with open sea all round, the same band read a few metres deep under the sand between the ring's texel
        // and the next in, and stood a breaker there; since M6 H8a the breakers read no depth landward of the shore
        // line either, so even that ring stands none.
        let (width, height) = (info.width as usize, info.height as usize);
        let mut open = info.texels.clone();
        for j in 0..height {
            for i in 0..width {
                if i == 0 || j == 0 || i == width - 1 || j == height - 1 {
                    open[j * width + i] = OPEN_SEA;
                }
            }
        }
        let open = ShoreMap::new(info.origin, info.texel, (info.width, info.height), open).expect("whole");
        let bobs = (0..100).map(|k| info.origin[0] + info.texel * (0.5 + k as f32 / 100.0)).any(|x| {
            ground.under(x, 0.0, 0.0).1 && train.breaker(&open.at(Vec2::new(x, 0.0)), 1.3).amplitude > 0.0
        });
        assert!(!bobs, "the shore line keeps an open sea's ring's breakers off the sand");
    }

    /// The sea's room is the budget its lakes and rivers leave, and its key moves with it and its cook.
    #[test]
    fn the_seas_room_and_key_follow_its_lakes() {
        let sea = body("bay", WaterShape::Ocean { height: 0.0 }, 2.0);
        assert_eq!(sea_room(std::slice::from_ref(&sea), Cook::Desktop).unwrap(), info_budget(Cook::Desktop));
        let pond = lake(&ELL, 1.5, 1.0);
        let lakes = [sea.clone(), pond.clone()];
        let used = rect(&pond, sizes(&lakes, Cook::Desktop).unwrap()[1].expect("drawn").texel).texels()
            * TEXEL_BYTES;
        assert_eq!(sea_room(&lakes, Cook::Desktop).unwrap(), info_budget(Cook::Desktop) - used);
        let key = |cook, room| sea_recipe(&sea, cook, room, None);
        assert_eq!(key(Cook::Desktop, 10), key(Cook::Desktop, 10));
        assert_ne!(key(Cook::Desktop, 10), key(Cook::Desktop, 11));
        assert_ne!(key(Cook::Desktop, 10), key(Cook::Mobile, 10));
    }
}
