//! A zone's water (M6 W2): lakes, rivers and the sea as data, and the query the simulation asks of them.
//!
//! A body is a flat surface at rest over a shape on the ground plane. A **lake** (a pond is a small one) is an
//! outline and a height; a **river** is a polyline of its own, each point with a height, a width and a speed,
//! running from its first point to its last, its surface falling along it; the **sea** is a height everywhere in
//! the zone, at most one a zone, where the ground decides the coast. Waves are presentation, an offset over
//! the rest surface the simulation never sees; so is the current, which a sample reports and nothing moves by.
//!
//! ```ron
//! water: [
//!     (name: "mill_pond", shape: Lake(outline: [(4.0, 4.0), (20.0, 6.0), (18.0, 22.0), (2.0, 18.0)], height: 1.2)),
//!     // Straight between its points: a bend is more points. Its surface falls from 3.0 to 1.2 m.
//!     (name: "mill_race", shape: River(points: [
//!         (at: (-30.0, 3.0, 10.0), width: 4.0, speed: 1.5),
//!         (at: (-10.0, 2.0, 12.0), width: 5.0, speed: 2.0),
//!         (at: (4.0, 1.2, 12.0), width: 6.0, speed: 0.5),
//!     ]), swim: false),
//!     (name: "bay", shape: Ocean(height: 0.0), material: Some("…"), probe: Some("harbour"), shore_margin: 4.0),
//!     (name: "ice_pond", shape: Lake(outline: […], height: 9.0), surface: Frozen),
//! ],
//! ```
//!
//! **Halves:** what the simulation reads (each body's shape, its surface's state and whether it swims) cooks into
//! [`ZoneSimulation::water`](crate::ZoneSimulation::water) and the digest; what only drawing reads (its material,
//! its reflection probe, the margin its surface runs onto land) into
//! [`ZonePresentation::water`](crate::ZonePresentation::water). A river's points are its own, never one of the
//! zone's splines, which are camera rails outside the digest. A zone with no water writes no water section in
//! its digest, so its digest is the one it had before water existed.
//!
//! **Drawn** (M6 W3a): each lake and river cooks with its zone into a mesh and an info texture of its own
//! ([`drawn`]), and one that names no probe has one placed for it ([`WaterBody::placed_probe`]). A river's
//! stretches, falls and effect sites are read along its points with its zone (M6 H3a, [`river`]).
//!
//! **The query:** [`WaterVolumes::at`] says whether a point is in water and which, with the surface over it, the
//! current there and how deep the water stands over the floor. The floor is the first thing a ray straight down
//! from the surface meets, which the caller's [`Floor`] casts (`sapphire_physics`' `PhysicsWorld::floor_below`
//! against the zone's statics), so the bed is the colliders' and needs no data of its own: a point under that
//! floor, as a sea's column under a hill of solid colliders is, isn't in that water, though it may be in a
//! lower body's, as a lake's under an aqueduct is. A ray cast from inside open mesh ground meets nothing (or
//! ground further down), so the body about to answer is asked one more ray, up from its surface
//! ([`Floor::ground_over`], `PhysicsWorld::ground_over`, M6 W2b): a surface under ground, the underside of
//! one-sided mesh or height-field ground or inside a solid, holds no water, so a point deep under a raised
//! lake on open mesh ground is in no sea below it. A downward-facing triangle or a solid's underside over a
//! surface (a ceiling, a deck, an arch) leaves it be; a one-sided mesh facing up over water (a deck authored
//! as a single sheet) reads as ground and hides the water under it, so a deck over water is a closed mesh or a
//! solid. A river's **fall** (a stretch steeper than [`river::FALL_DEGREES`]) is a sheet [`FALL_SHEET`] thick
//! under its sloped surface, not the volume under it, and nobody swims in the sheet; under its foot's level the
//! river stands at its foot, behind the curtain as past it (its plunge pool), and between the two the air behind
//! the curtain is in no water. A point that isn't a number is in no water. The query is plain arithmetic over the
//! cooked values, with no transcendental and no allocation, so a fixed step may ask it.

use bevy_reflect::Reflect;
use sapphire_serialize::AssetId;
use serde::{Deserialize, Serialize};

use crate::document::{check_name, check_position};
use crate::grid::MAX_COORDINATE;
use crate::reflections::{ParallaxBox, ReflectionProbe};

pub mod drawn;
pub mod ice;
pub mod river;

pub use drawn::{ArchivedWaterMesh, InfoTexture, WATER_MESH_EXTENSION, WaterMesh, WaterVertex, water_part};
pub use river::{
    CookedFall, CookedRiver, CookedStretch, FALL_FOOT_EFFECT, RAPIDS_EFFECT, WaterSite, WaterSiteKind,
};

/// The most water bodies a zone may hold (spec §3.4).
pub const MAX_BODIES: usize = 16;
/// The most points a lake's outline may hold.
pub const MAX_OUTLINE_POINTS: usize = 256;
/// The most points a river may hold.
pub const MAX_RIVER_POINTS: usize = 256;
/// The narrowest a river may run, in metres.
pub const MIN_RIVER_WIDTH: f32 = 0.1;
/// The widest a river may run, in metres.
pub const MAX_RIVER_WIDTH: f32 = 1024.0;
/// The fastest a river's current may run, in metres a second.
pub const MAX_RIVER_SPEED: f32 = 32.0;
/// The shortest a river's stretch may be across the ground, in metres: a fall is a steep stretch, never a
/// vertical one, so its current has a way to point.
pub const MIN_STRETCH: f32 = 0.01;
/// The smallest area a lake's outline may enclose, in square metres.
pub const MIN_LAKE_AREA: f32 = 0.01;
/// The widest margin a body's surface may run onto land, in metres.
pub const MAX_SHORE_MARGIN: f32 = 64.0;
/// The margin a body's surface runs onto land when its document doesn't say.
pub const DEFAULT_SHORE_MARGIN: f32 = 1.0;
/// How far under a body's surface [`WaterVolumes::at`] looks for its floor, in metres. Water deeper than this
/// reports no depth. It looks as far over the surface for ground standing over it.
pub const FLOOR_REACH: f32 = 256.0;
/// How thick a river's fall is, in metres across its sheet (M6 W2b): the water [`WaterVolumes::at`] finds over a
/// fall, square to its surface and under it, rather than the volume under that surface, so the air behind a
/// curtain is in no water. The same for every fall, whatever its drop or width, as thin as a curtain reads and
/// thick enough that a character running through it at 10 m/s, 0.17 m a tick at 60 Hz, is in it on some tick.
pub const FALL_SHEET: f32 = 0.4;

/// What kind of water a body is.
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
#[rkyv(derive(Debug, PartialEq, Eq), compare(PartialEq))]
pub enum WaterKind {
    Lake,
    River,
    Ocean,
}

/// What state a body's surface is in.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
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
#[rkyv(derive(Debug, PartialEq, Eq), compare(PartialEq))]
pub enum WaterSurface {
    #[default]
    Liquid,
    /// Ice over the water. Whether anyone stands on it is a collider's business: the query still reports the
    /// water under it, frozen.
    Frozen,
}

/// One water body, as a zone document places it (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct WaterBody {
    /// Unique among the zone's water: its identity, whose hash a sample's body is cooked in the order of.
    pub name: String,
    pub shape: WaterShape,
    #[serde(default, skip_serializing_if = "is_liquid")]
    pub surface: WaterSurface,
    /// The material its surface draws with, by its sidecar's ID: the water family's look. With none, the
    /// renderer's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<AssetId>,
    /// Whether a character swims in it rather than wading through.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub swim: bool,
    /// The reflection probe its surface reflects, by its name in the zone's `reflections`. With none, the
    /// cook places one over its surface ([`WaterBody::placed_probe`]), but for the sea's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<String>,
    /// How far its drawn surface runs onto land past its shape, in metres, for the shore's wet film.
    #[serde(default = "default_shore_margin")]
    pub shore_margin: f32,
}

/// The ground plane's shape a body's surface lies over, and its height.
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
pub enum WaterShape {
    /// Inside a simple polygon of `(x, z)` points, in either winding, at `height` metres.
    Lake { outline: Vec<[f32; 2]>, height: f32 },
    /// Along straight stretches between its points, from the first to the last.
    River { points: Vec<RiverPoint> },
    /// Everywhere in the zone at `height` metres, under which the ground is land.
    Ocean { height: f32 },
}

/// A point of a river's polyline. Between two, each value runs straight from one to the other.
#[derive(
    Clone,
    Copy,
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
pub struct RiverPoint {
    /// Its surface's middle, in metres in the zone's space.
    pub at: [f32; 3],
    /// From bank to bank, in metres.
    pub width: f32,
    /// How fast its current runs downstream, in metres a second.
    #[serde(default)]
    pub speed: f32,
}

fn is_liquid(surface: &WaterSurface) -> bool {
    *surface == WaterSurface::Liquid
}

fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_true(value: &bool) -> bool {
    *value
}

fn default_shore_margin() -> f32 {
    DEFAULT_SHORE_MARGIN
}

impl WaterShape {
    #[must_use]
    pub fn kind(&self) -> WaterKind {
        match self {
            Self::Lake { .. } => WaterKind::Lake,
            Self::River { .. } => WaterKind::River,
            Self::Ocean { .. } => WaterKind::Ocean,
        }
    }

    /// Whether it's a shape the query can answer over, or what's wrong with it, by the field at fault.
    pub(crate) fn check(&self) -> Result<(), (String, String)> {
        match self {
            Self::Lake { outline, height } => {
                check_height(*height).map_err(|problem| ("shape.height".to_owned(), problem))?;
                check_outline(outline.len(), MAX_OUTLINE_POINTS, |index| outline[index])
                    .map_err(|problem| ("shape.outline".to_owned(), problem))
            }
            Self::River { points } => check_river(points.len(), |index| points[index]),
            Self::Ocean { height } => {
                check_height(*height).map_err(|problem| ("shape.height".to_owned(), problem))
            }
        }
    }

    /// The rest surface over `(x, z)` and the current there, if it covers that column: the surface and current
    /// [`ArchivedCookedWaterVolume::column`] answers of the same shape cooked, by the same arithmetic. Over a river's
    /// fall that is its sloped surface, the sheet's top: [`Self::water_column`] has the sheet and its foot.
    #[must_use]
    pub fn column(&self, x: f32, z: f32) -> Option<(f32, [f32; 2])> {
        self.water_column(x, z).map(|column| (column.surface_y, column.flow))
    }

    /// What it holds over `(x, z)`, if it covers that column: the rest surface, the current and, over a river's fall,
    /// its sheet and foot (M6 W2b), all [`ArchivedCookedWaterVolume::column`] answers of the same shape cooked, by the
    /// same arithmetic. Presentation reads a body's water through it (the stage's water twin, M6 Z3), so a fall's
    /// sheet is the same there as in [`WaterVolumes::at`].
    #[must_use]
    pub fn water_column(&self, x: f32, z: f32) -> Option<WaterColumn> {
        let (min, max) = self.bounds();
        if !(min[0] <= x && x <= max[0] && min[1] <= z && z <= max[1]) {
            return None;
        }
        self.water_column_in_bounds(x, z)
    }

    /// As [`Self::water_column`] for repeated queries. The caller must first check that `(x, z)` lies
    /// inside this shape's current [`Self::bounds`], inclusive. Outside, even the sea would answer.
    #[must_use]
    pub fn water_column_in_bounds(&self, x: f32, z: f32) -> Option<WaterColumn> {
        match self {
            Self::Lake { outline, height } => {
                inside(outline.len(), |index| outline[index], x, z).then_some(WaterColumn::still(*height))
            }
            Self::River { points } => river_column(points.len(), |index| points[index], x, z),
            Self::Ocean { height } => Some(WaterColumn::still(*height)),
        }
    }

    /// Its rest surface's lowest and highest heights, in metres: a lake's and the sea's one height, a river's
    /// over its points.
    #[must_use]
    pub fn heights(&self) -> (f32, f32) {
        match self {
            Self::Lake { height, .. } | Self::Ocean { height } => (*height, *height),
            Self::River { points } => {
                points.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), point| {
                    (low.min(point.at[1]), high.max(point.at[1]))
                })
            }
        }
    }

    /// Around it on the ground plane: `[min x, min z]` and `[max x, max z]`, a river's banks included, the sea's
    /// the whole zone. Only comparisons and a halving, so it's the same on every machine.
    #[must_use]
    pub fn bounds(&self) -> ([f32; 2], [f32; 2]) {
        match self {
            Self::Lake { outline, .. } => bounds_of(outline.iter().map(|&point| (point, 0.0))),
            Self::River { points } => {
                bounds_of(points.iter().map(|point| ([point.at[0], point.at[2]], point.width * 0.5)))
            }
            Self::Ocean { .. } => ([-MAX_COORDINATE; 2], [MAX_COORDINATE; 2]),
        }
    }
}

/// Around points, each grown by its own reach.
fn bounds_of(points: impl Iterator<Item = ([f32; 2], f32)>) -> ([f32; 2], [f32; 2]) {
    let mut min = [f32::INFINITY; 2];
    let mut max = [f32::NEG_INFINITY; 2];
    for ([x, z], reach) in points {
        for (axis, value) in [x, z].into_iter().enumerate() {
            if value - reach < min[axis] {
                min[axis] = value - reach;
            }
            if value + reach > max[axis] {
                max[axis] = value + reach;
            }
        }
    }
    (min, max)
}

impl WaterBody {
    /// Whether it's a body a cook can take, or what's wrong with it, by the field at fault. Its probe's name
    /// is the document's to check, against its reflections.
    pub(crate) fn check(&self) -> Result<(), (String, String)> {
        check_name(&self.name).map_err(|problem| ("name".to_owned(), problem))?;
        self.shape.check()?;
        check_shore_margin(self.shore_margin).map_err(|problem| ("shore_margin".to_owned(), problem))?;
        if let Some(probe) = &self.probe {
            check_name(probe).map_err(|problem| ("probe".to_owned(), problem))?;
        }
        Ok(())
    }
}

/// How high over a body's surface the probe the cook places for it stands, in metres.
pub const PROBE_LIFT: f32 = 2.0;
/// How far past a body's drawn surface, on the ground plane, the box of the probe the cook places for it
/// reaches, in metres.
pub const PROBE_REACH: f32 = 8.0;
/// How far under a body's lowest surface the box of the probe the cook places for it reaches, in metres.
pub const PROBE_DEPTH: f32 = 4.0;
/// How far over a body's highest surface the box of the probe the cook places for it reaches, in metres.
pub const PROBE_HEIGHT: f32 = 16.0;

impl WaterBody {
    /// The reflection probe the cook places for it (M6 W3a), if it names none and isn't the sea, under its own
    /// name, which the zone's `reflections` then mustn't use: [`PROBE_LIFT`] over its surface, a lake's over
    /// the middle of its outline's bounds (or, where that's land, of the widest span of water through it) and a
    /// river's over the point halfway along it; its box its drawn
    /// surface's bounds (its shape's grown by its `shore_margin`) grown by [`PROBE_REACH`], from
    /// [`PROBE_DEPTH`] under its lowest surface to [`PROBE_HEIGHT`] over its highest, clipped to the
    /// zone's coordinate limits. Halvings, sums and a
    /// river's stretches' square roots, each correctly rounded, so it's the same on every machine. The sea
    /// reflects the sky until it has a grid of its own (H1b).
    #[must_use]
    pub fn placed_probe(&self) -> Option<ReflectionProbe> {
        if self.probe.is_some() {
            return None;
        }
        let ([x, z], y) = match &self.shape {
            WaterShape::Lake { outline, height } => (lake_middle(outline), *height),
            WaterShape::River { points } => river_halfway(points),
            WaterShape::Ocean { .. } => return None,
        };
        let (min, max) = self.shape.bounds();
        let (low, high) = self.shape.heights();
        let reach = self.shore_margin + PROBE_REACH;
        Some(ReflectionProbe {
            name: self.name.clone(),
            position: [x, y + PROBE_LIFT, z],
            parallax: ParallaxBox {
                min: [min[0] - reach, low - PROBE_DEPTH, min[1] - reach].map(|v| v.max(-MAX_COORDINATE)),
                max: [max[0] + reach, high + PROBE_HEIGHT, max[1] + reach].map(|v| v.min(MAX_COORDINATE)),
            },
        })
    }
}

/// Where over a lake its probe stands: the middle of its outline's bounds if that's water, or else, as for an L
/// or a crescent, the middle of the widest span of water along the line through it.
fn lake_middle(outline: &[[f32; 2]]) -> [f32; 2] {
    let (min, max) = bounds_of(outline.iter().map(|&point| (point, 0.0)));
    let [x, z] = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5];
    let point = |index: usize| outline[index];
    if inside(outline.len(), point, x, z) {
        return [x, z];
    }
    let mut crossings: Vec<f32> = Vec::new();
    let mut previous = outline[outline.len() - 1];
    for &next in outline {
        if (previous[1] > z) != (next[1] > z) {
            crossings
                .push(previous[0] + (z - previous[1]) * (next[0] - previous[0]) / (next[1] - previous[1]));
        }
        previous = next;
    }
    crossings.sort_by(f32::total_cmp);
    // Even-odd, as `inside` counts: water runs between the first and second crossings, the third and fourth.
    let widest = crossings.as_chunks::<2>().0.iter().fold(None::<[f32; 2]>, |widest, &span| match widest {
        Some(best) if best[1] - best[0] >= span[1] - span[0] => Some(best),
        _ => Some(span),
    });
    widest.map_or([x, z], |[from, to]| [(from + to) * 0.5, z])
}

/// The middle `(x, z)` of a river's centreline, by its length across the ground, and its surface there.
fn river_halfway(points: &[RiverPoint]) -> ([f32; 2], f32) {
    let length = |from: &RiverPoint, to: &RiverPoint| {
        let (dx, dz) = (to.at[0] - from.at[0], to.at[2] - from.at[2]);
        (dx * dx + dz * dz).sqrt()
    };
    let total: f32 = points.windows(2).map(|pair| length(&pair[0], &pair[1])).sum();
    let mut left = total * 0.5;
    for pair in points.windows(2) {
        let stretch = length(&pair[0], &pair[1]);
        if left <= stretch {
            // A stretch is at least `MIN_STRETCH` long, so the share is a number.
            let t = left / stretch;
            let along = |axis: usize| pair[0].at[axis] + (pair[1].at[axis] - pair[0].at[axis]) * t;
            return ([along(0), along(2)], along(1));
        }
        left -= stretch;
    }
    let last = points[points.len() - 1].at;
    ([last[0], last[2]], last[1])
}

/// Whether `points` are an outline a lake may have, or what's wrong with them: a simple polygon of some area,
/// of 3 to twice [`MAX_OUTLINE_POINTS`] points (a grown corner may be two) within the zone's reach. The cook
/// holds a lake's outline grown by its margin to it, as the document's check holds the outline.
pub fn check_outline_points(points: &[[f32; 2]]) -> Result<(), String> {
    check_outline(points.len(), 2 * MAX_OUTLINE_POINTS, |index| points[index])
}

fn check_height(height: f32) -> Result<(), String> {
    check_position([0.0, height, 0.0])
        .map_err(|_| format!("{height} isn't a finite height within {MAX_COORDINATE} m"))
}

pub(crate) fn check_shore_margin(margin: f32) -> Result<(), String> {
    if margin.is_finite() && (0.0..=MAX_SHORE_MARGIN).contains(&margin) {
        Ok(())
    } else {
        Err(format!("{margin} isn't from 0 to {MAX_SHORE_MARGIN} m"))
    }
}

/// Whether an outline of `count` points is a simple polygon of some area, or what's wrong with it: no two of
/// its edges meet but neighbours at their shared corner.
fn check_outline(count: usize, most: usize, point: impl Fn(usize) -> [f32; 2]) -> Result<(), String> {
    if !(3..=most).contains(&count) {
        return Err(format!("{count} points isn't from 3 to {most}"));
    }
    for index in 0..count {
        let [x, z] = point(index);
        check_position([x, 0.0, z]).map_err(|problem| format!("point {index}: {problem}"))?;
    }
    let edge = |index: usize| (point(index), point((index + 1) % count));
    // Sum triangles relative to the first corner. Products of absolute world
    // coordinates can lose the whole area of a small lake near the zone limits.
    let [x, z] = point(0).map(f64::from);
    let mut twice_area = 0.0f64;
    for first in 0..count {
        let (a, b) = edge(first);
        if a == b {
            return Err(format!("points {first} and {} are one point", (first + 1) % count));
        }
        let [ax, az] = a.map(f64::from);
        let [bx, bz] = b.map(f64::from);
        twice_area += (ax - x) * (bz - z) - (bx - x) * (az - z);
        // Every later edge but the two that share a corner with this one.
        for second in first + 2..count {
            if first == 0 && second == count - 1 {
                continue;
            }
            let (c, d) = edge(second);
            if segments_meet(a, b, c, d) {
                return Err(format!("its edges from point {first} and from point {second} cross or touch"));
            }
        }
    }
    // Every point is finite and within the zone's reach, so the area is a number.
    if twice_area.abs() * 0.5 < f64::from(MIN_LAKE_AREA) {
        return Err(format!("it encloses less than {MIN_LAKE_AREA} m²"));
    }
    Ok(())
}

/// Whether a river of `count` points is one the query can follow, or what's wrong with it, by the field at
/// fault.
fn check_river(count: usize, point: impl Fn(usize) -> RiverPoint) -> Result<(), (String, String)> {
    if !(2..=MAX_RIVER_POINTS).contains(&count) {
        return Err((
            "shape.points".to_owned(),
            format!("{count} points isn't from 2 to {MAX_RIVER_POINTS}"),
        ));
    }
    for index in 0..count {
        let field = |name: &str| format!("shape.points[{index}].{name}");
        let RiverPoint { at, width, speed } = point(index);
        check_position(at).map_err(|problem| (field("at"), problem))?;
        if !(width.is_finite() && (MIN_RIVER_WIDTH..=MAX_RIVER_WIDTH).contains(&width)) {
            return Err((
                field("width"),
                format!("{width} isn't from {MIN_RIVER_WIDTH} to {MAX_RIVER_WIDTH} m"),
            ));
        }
        if !(speed.is_finite() && (0.0..=MAX_RIVER_SPEED).contains(&speed)) {
            return Err((field("speed"), format!("{speed} isn't from 0 to {MAX_RIVER_SPEED} m/s")));
        }
        if index > 0 {
            let before = point(index - 1).at;
            let (dx, dz) = (at[0] - before[0], at[2] - before[2]);
            if dx * dx + dz * dz < MIN_STRETCH * MIN_STRETCH {
                let problem =
                    format!("it's less than {MIN_STRETCH} m across the ground from the point before");
                return Err((field("at"), problem));
            }
        }
    }
    Ok(())
}

/// Twice the signed area of the triangle `a`, `b`, `c`: its sign says which side of `a`→`b` `c` lies on.
fn orient(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Whether `c`, on the line through `a` and `b`, lies between them.
fn within(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    (0..2).all(|axis| a[axis].min(b[axis]) <= c[axis] && c[axis] <= a[axis].max(b[axis]))
}

/// Whether segments `a`→`b` and `c`→`d` share a point.
fn segments_meet(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    let (abc, abd) = (orient(a, b, c), orient(a, b, d));
    let (cda, cdb) = (orient(c, d, a), orient(c, d, b));
    if ((abc > 0.0 && abd < 0.0) || (abc < 0.0 && abd > 0.0))
        && ((cda > 0.0 && cdb < 0.0) || (cda < 0.0 && cdb > 0.0))
    {
        return true;
    }
    (abc == 0.0 && within(a, b, c))
        || (abd == 0.0 && within(a, b, d))
        || (cda == 0.0 && within(c, d, a))
        || (cdb == 0.0 && within(c, d, b))
}

/// A body as the simulation reads it: its shape on the ground and the bounds around it, in
/// [`ZoneSimulation::water`](crate::ZoneSimulation::water), by ascending ID.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedWaterVolume {
    /// The name's hash ([`Name`](sapphire_core::Name)).
    pub id: u64,
    pub name: String,
    pub shape: WaterShape,
    pub surface: WaterSurface,
    pub swim: bool,
    /// Around the shape on the ground plane, `[x, z]` (a river's grown by half its width; an ocean's the
    /// zone's whole reach), which a reader checks against the shape.
    pub bounds_min: [f32; 2],
    pub bounds_max: [f32; 2],
}

/// A body as only drawing reads it, in [`ZonePresentation::water`](crate::ZonePresentation::water), in the
/// simulation's order.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedWaterSurface {
    /// Its volume's ID.
    pub id: u64,
    /// The material its surface draws with.
    pub material: Option<AssetId>,
    /// The probe it reflects: its place in the zone's reflection probes, which keep the document's order.
    pub probe: Option<u32>,
    /// How far its drawn surface runs onto land, in metres.
    pub shore_margin: f32,
    /// Its surface as drawn (`.swater`, M6 W3a): its mesh and its info texture, a sub-asset of the zone
    /// ([`drawn`]); the sea's, whose grid isn't cooked (H1b), its coast's info texture alone (M6 H2). None in a
    /// zone cooked before version 14, and for a sea cooked before H2.
    pub mesh: Option<AssetId>,
    /// A river's stretches, falls and effect sites (M6 H3a, [`river`]): none for a lake or the sea, in a zone
    /// cooked before version 15, or where a zone's cook was given none.
    pub river: Option<CookedRiver>,
}

/// What [`WaterVolumes::at`] found at a point in water.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterSample {
    /// The rest surface over the point, in metres: flat, waves being presentation's.
    pub surface_y: f32,
    /// The current there, `[x, z]` in metres a second: downstream along a river, still elsewhere.
    pub flow: [f32; 2],
    /// Which body: its place in the zone's water ([`WaterVolumes::body`]).
    pub body: u16,
    pub kind: WaterKind,
    pub surface: WaterSurface,
    /// Whether a character swims in it: its body's say, and never in a fall's sheet (M6 W2b).
    pub swim: bool,
    /// How deep the water stands over the floor under the point, in metres; `None` when the floor is further
    /// down than [`FLOOR_REACH`], or there is none.
    pub depth: Option<f32>,
}

/// What a body holds over one column of the ground: the rest surface there, the current, and, over a fall, how far
/// down its sheet reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterColumn {
    /// The rest surface, in metres.
    pub surface_y: f32,
    /// The current, `[x, z]` in metres a second.
    pub flow: [f32; 2],
    /// Over a river's fall (M6 W2b), its falling sheet and its foot. `None` where the water stands on its floor.
    pub sheet: Option<FallSheet>,
}

/// A river's fall over a column (M6 W2b): a sheet under its sloped surface, and the river standing at its foot's
/// height under that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FallSheet {
    /// How far straight down from the surface the sheet reaches, in metres: [`FALL_SHEET`] across the sheet, more
    /// measured straight down the steeper it falls.
    pub reach: f32,
    /// The height of the fall's foot, where the last of its run of steep stretches ends, in metres: at or under it
    /// the river stands at that height on its floor, behind the curtain as past it (its plunge pool).
    pub foot_y: f32,
    /// The current at the foot, `[x, z]` in metres a second: its last steep stretch's way at the foot's speed.
    pub foot_flow: [f32; 2],
}

impl WaterColumn {
    /// Still water standing on its floor, its surface at `surface_y`: a lake's, the sea's.
    #[must_use]
    pub const fn still(surface_y: f32) -> Self {
        Self { surface_y, flow: [0.0; 2], sheet: None }
    }
}

/// Where the floor is under a body's surface: the height of the first thing straight down from `(x, from_y, z)`
/// within `reach` metres, if anything. A closure taking those four is one; the simulation's casts a ray against
/// the zone's static colliders (`sapphire_physics`' `PhysicsWorld::floor_below`).
pub trait Floor {
    fn below(&self, x: f32, from_y: f32, z: f32, reach: f32) -> Option<f32>;

    /// Whether a body's surface at `(x, y, z)` lies under ground (M6 W2b): whether the first thing straight up
    /// from it within `reach` metres faces away from it, the underside of one-sided ground, or it's inside a
    /// solid. The simulation's casts a ray up against the zone's static colliders (`sapphire_physics`'
    /// `PhysicsWorld::ground_over`). A closure answers no, as ground with no underside would: it casts no ray.
    fn ground_over(&self, x: f32, y: f32, z: f32, reach: f32) -> bool {
        let _ = (x, y, z, reach);
        false
    }
}

impl<F: Fn(f32, f32, f32, f32) -> Option<f32>> Floor for F {
    fn below(&self, x: f32, from_y: f32, z: f32, reach: f32) -> Option<f32> {
        self(x, from_y, z, reach)
    }
}

/// What [`WaterVolumes`] asks of a body: a cooked one as the zone holds it, archived, or as a simulation keeps it
/// once the zone's bytes are gone ([`CookedWaterVolume`], M6 A19), each answering by the same arithmetic.
pub trait WaterVolume {
    /// What it holds over `(x, z)`, if its shape covers that column.
    fn column(&self, x: f32, z: f32) -> Option<WaterColumn>;
    fn kind(&self) -> WaterKind;
    fn surface(&self) -> WaterSurface;
    /// Whether a character swims in it.
    fn swims(&self) -> bool;
}

/// A zone's water, asked where the water is (see the [module docs](self)). Borrows the cooked zone's bodies and a
/// [`Floor`]; building one and asking it allocate nothing.
#[derive(Clone, Copy)]
pub struct WaterVolumes<'a, F, V = ArchivedCookedWaterVolume> {
    bodies: &'a [V],
    floor: F,
}

impl<'a, F: Floor> WaterVolumes<'a, F> {
    /// Over a cooked zone's simulation half, which [`Zone::read`](crate::Zone::read) checked.
    pub fn new(simulation: &'a crate::ArchivedZoneSimulation, floor: F) -> Self {
        Self { bodies: simulation.water.as_slice(), floor }
    }
}

impl<'a, F: Floor, V: WaterVolume> WaterVolumes<'a, F, V> {
    /// Over a zone's bodies in its order, which is by ID: a cooked zone's, or what a simulation kept of them.
    pub fn over(bodies: &'a [V], floor: F) -> Self {
        Self { bodies, floor }
    }

    /// Whether the zone has any water.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// The body a sample names.
    #[must_use]
    pub fn body(&self, body: u16) -> Option<&'a V> {
        self.bodies.get(usize::from(body))
    }

    /// The water at a point, if it's in any: at or under a body's surface over its shape (within its sheet, over
    /// a river's fall), not under the floor a ray down from that surface meets, and with that surface not under
    /// ground by a ray up from it ([`Floor::ground_over`]). Where bodies overlap, they're tried from the highest
    /// surface over the point down, the first in the zone's order on a tie, and the first whose floor doesn't
    /// stand over the point and whose surface isn't under ground answers: a lake under an aqueduct holds a
    /// swimmer under the aqueduct's channel, whose ray stops at its bed, and the sea under a raised lake on open
    /// mesh ground holds nobody inside that ground. The rays down are one where the highest body's floor holds
    /// the point, as it does wherever bodies don't overlap, and at most one for each height over it; the rays up
    /// one where the body tried answers, and at most one for each height tried after it; so never more than
    /// [`MAX_BODIES`] of each.
    #[must_use]
    pub fn at(&self, x: f32, y: f32, z: f32) -> Option<WaterSample> {
        // The bodies whose water holds the point's height, highest surface first, each with whether that's a
        // fall's sheet: a zone holds at most `MAX_BODIES`, which `Zone::read` holds it to, so they fit with no
        // allocation.
        let mut over = [(0usize, 0.0f32, [0.0f32; 2], false); MAX_BODIES];
        let mut count = 0;
        for (index, body) in self.bodies.iter().enumerate().take(MAX_BODIES) {
            let Some(WaterColumn { surface_y, flow, sheet }) = body.column(x, z) else {
                continue;
            };
            // Not under its surface, or not a point at all: a NaN height is in no water, as before the bodies
            // were tried in turn.
            if y.is_nan() || y > surface_y {
                continue;
            }
            // Over a fall, the river stands at its foot's height under that, on its floor, and over it only the
            // sheet holds water: the air behind the curtain, between the two, isn't in the river.
            let (surface_y, flow, falling) = match sheet {
                Some(fall) if y <= fall.foot_y => (fall.foot_y, fall.foot_flow, false),
                Some(fall) if y < surface_y - fall.reach => continue,
                Some(_) => (surface_y, flow, true),
                None => (surface_y, flow, false),
            };
            // After every one at or over it, so a tie keeps the zone's order.
            let mut at = count;
            while at > 0 && over[at - 1].1 < surface_y {
                over[at] = over[at - 1];
                at -= 1;
            }
            over[at] = (index, surface_y, flow, falling);
            count += 1;
        }
        // The last ray each way: the height it started at, and what it found.
        let mut down: Option<(f32, Option<f32>)> = None;
        let mut up: Option<(f32, bool)> = None;
        for &(index, surface_y, flow, falling) in &over[..count] {
            // A ray from the height the last one started at meets what it met.
            let floor = match down {
                Some((from, floor)) if from == surface_y => floor,
                _ => self.floor.below(x, surface_y, z, FLOOR_REACH),
            };
            down = Some((surface_y, floor));
            if floor.is_some_and(|floor| y < floor) {
                continue;
            }
            let buried = match up {
                Some((from, buried)) if from == surface_y => buried,
                _ => self.floor.ground_over(x, surface_y, z, FLOOR_REACH),
            };
            up = Some((surface_y, buried));
            if buried {
                continue;
            }
            let body = &self.bodies[index];
            return Some(WaterSample {
                surface_y,
                flow,
                body: index as u16,
                kind: body.kind(),
                surface: body.surface(),
                swim: body.swims() && !falling,
                depth: floor.map(|floor| surface_y - floor),
            });
        }
        None
    }
}

impl ArchivedWaterShape {
    #[must_use]
    pub fn kind(&self) -> WaterKind {
        match self {
            Self::Lake { .. } => WaterKind::Lake,
            Self::River { .. } => WaterKind::River,
            Self::Ocean { .. } => WaterKind::Ocean,
        }
    }
}

impl ArchivedWaterSurface {
    #[must_use]
    pub fn to_native(&self) -> WaterSurface {
        match self {
            Self::Liquid => WaterSurface::Liquid,
            Self::Frozen => WaterSurface::Frozen,
        }
    }
}

impl ArchivedRiverPoint {
    #[must_use]
    pub fn to_native(&self) -> RiverPoint {
        RiverPoint {
            at: self.at.each_ref().map(|value| value.to_native()),
            width: self.width.to_native(),
            speed: self.speed.to_native(),
        }
    }
}

impl ArchivedCookedWaterVolume {
    /// The body as a simulation keeps it once the zone's bytes are gone (M6 A19): the same values, which
    /// [`WaterVolume`] answers by the same arithmetic.
    #[must_use]
    pub fn to_native(&self) -> CookedWaterVolume {
        let native = |values: &rkyv::Archived<[f32; 2]>| values.each_ref().map(|value| value.to_native());
        let shape = match &self.shape {
            ArchivedWaterShape::Lake { outline, height } => {
                WaterShape::Lake { outline: outline.iter().map(native).collect(), height: height.to_native() }
            }
            ArchivedWaterShape::River { points } => {
                WaterShape::River { points: points.iter().map(ArchivedRiverPoint::to_native).collect() }
            }
            ArchivedWaterShape::Ocean { height } => WaterShape::Ocean { height: height.to_native() },
        };
        CookedWaterVolume {
            id: self.id.to_native(),
            name: self.name.as_str().to_owned(),
            shape,
            surface: self.surface(),
            swim: self.swim,
            bounds_min: native(&self.bounds_min),
            bounds_max: native(&self.bounds_max),
        }
    }

    #[must_use]
    pub fn kind(&self) -> WaterKind {
        self.shape.kind()
    }

    #[must_use]
    pub fn surface(&self) -> WaterSurface {
        self.surface.to_native()
    }

    /// Around its shape on the ground plane, `[x, z]`.
    #[must_use]
    pub fn bounds(&self) -> ([f32; 2], [f32; 2]) {
        let native = |values: &rkyv::Archived<[f32; 2]>| values.each_ref().map(|value| value.to_native());
        (native(&self.bounds_min), native(&self.bounds_max))
    }

    /// What it holds over `(x, z)`, if its shape covers that column.
    #[must_use]
    pub fn column(&self, x: f32, z: f32) -> Option<WaterColumn> {
        let (min, max) = self.bounds();
        if !(min[0] <= x && x <= max[0] && min[1] <= z && z <= max[1]) {
            return None;
        }
        match &self.shape {
            ArchivedWaterShape::Lake { outline, height } => {
                let point = |index: usize| outline[index].each_ref().map(|value| value.to_native());
                inside(outline.len(), point, x, z).then(|| WaterColumn::still(height.to_native()))
            }
            ArchivedWaterShape::River { points } => {
                river_column(points.len(), |index| points[index].to_native(), x, z)
            }
            ArchivedWaterShape::Ocean { height } => Some(WaterColumn::still(height.to_native())),
        }
    }
}

impl WaterVolume for ArchivedCookedWaterVolume {
    fn column(&self, x: f32, z: f32) -> Option<WaterColumn> {
        Self::column(self, x, z)
    }

    fn kind(&self) -> WaterKind {
        Self::kind(self)
    }

    fn surface(&self) -> WaterSurface {
        Self::surface(self)
    }

    fn swims(&self) -> bool {
        self.swim
    }
}

impl WaterVolume for CookedWaterVolume {
    /// As the archived body's: its cooked bounds first, then its shape.
    fn column(&self, x: f32, z: f32) -> Option<WaterColumn> {
        let ([min_x, min_z], [max_x, max_z]) = (self.bounds_min, self.bounds_max);
        if !(min_x <= x && x <= max_x && min_z <= z && z <= max_z) {
            return None;
        }
        self.shape.water_column_in_bounds(x, z)
    }

    fn kind(&self) -> WaterKind {
        self.shape.kind()
    }

    fn surface(&self) -> WaterSurface {
        self.surface
    }

    fn swims(&self) -> bool {
        self.swim
    }
}

/// Where the river `id` among `volumes` enters the lake it ends in and where it ends (M6 H3b), `[enters, ends]`, in
/// metres across the ground from its first point (its ribbon's `v`), or `None` where it ends in no lake. It ends in
/// a lake whose outline holds its last point, or failing one, a lake whose outline comes within half the river's
/// width there of it, since its ribbon reaches that far past its end; it enters where its line last crosses into
/// that outline, or at its last point where that stops short of it or no crossing is found. Only there does its
/// current come to rest ([`river::rest_reach`]); a river ending at the zone's edge, the sea or nowhere runs to its
/// end. `None` for a body that isn't a river.
#[must_use]
pub fn river_mouth(volumes: &[ArchivedCookedWaterVolume], id: u64) -> Option<[f32; 2]> {
    let river = volumes.iter().find(|volume| volume.id.to_native() == id)?;
    let ArchivedWaterShape::River { points } = &river.shape else { return None };
    let point = |index: usize| points[index].to_native();
    let last = point(points.len().checked_sub(1)?);
    let (x, z, half) = (last.at[0], last.at[2], 0.5 * last.width);
    let lakes = || {
        volumes.iter().filter(|volume| volume.id.to_native() != id).filter_map(|volume| match &volume.shape {
            ArchivedWaterShape::Lake { outline, .. } => Some(outline),
            _ => None,
        })
    };
    let holds = |outline: &rkyv::Archived<Vec<[f32; 2]>>| {
        inside(outline.len(), |index| outline[index].each_ref().map(|value| value.to_native()), x, z)
    };
    let near = |outline: &rkyv::Archived<Vec<[f32; 2]>>| {
        let corner = |index: usize| outline[index].each_ref().map(|value| value.to_native());
        (0..outline.len())
            .any(|index| off_edge(corner(index), corner((index + 1) % outline.len()), x, z) <= half)
    };
    // A lake holding its last point before one merely near it.
    let (outline, held) = lakes()
        .find(|outline| holds(outline))
        .map(|outline| (outline, true))
        .or_else(|| lakes().find(|outline| near(outline)).map(|outline| (outline, false)))?;
    // Its length to each point, across the ground, as the river cook measures `along`.
    let mut along = vec![0.0f32; points.len()];
    for index in 1..points.len() {
        let (from, to) = (point(index - 1).at, point(index).at);
        let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
        along[index] = along[index - 1] + (dx * dx + dz * dz).sqrt();
    }
    let end = along[points.len() - 1];
    if !held {
        return Some([end, end]);
    }
    let corner = |index: usize| outline[index].each_ref().map(|value| value.to_native());
    for index in (1..points.len()).rev() {
        let (from, to) = (point(index - 1).at, point(index).at);
        // A crossing beyond the end must not hide an earlier entry. If rounding
        // puts the only crossing past the end, the fallback below uses the end.
        let crossing = (0..outline.len())
            .filter_map(|edge| {
                let (a, b) = (corner(edge), corner((edge + 1) % outline.len()));
                crossing([from[0], from[2]], [to[0], to[2]], a, b).filter(|t| *t <= 1.0)
            })
            .reduce(f32::max);
        if let Some(t) = crossing {
            let entry = along[index - 1] + t * (along[index] - along[index - 1]);
            return Some([entry.min(end), end]);
        }
    }
    // No crossing found (a line wholly inside the lake, or a last point on its edge that rounding put inside): it
    // enters at its end, as a river stopping short of the shore does.
    Some([end, end])
}

/// How far `(x, z)` lies from the edge `a` to `b`, in metres.
fn off_edge(a: [f32; 2], b: [f32; 2], x: f32, z: f32) -> f32 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let length_squared = dx * dx + dz * dz;
    let t = if length_squared > 0.0 {
        (((x - a[0]) * dx + (z - a[1]) * dz) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (ox, oz) = (x - (a[0] + dx * t), z - (a[1] + dz * t));
    (ox * ox + oz * oz).sqrt()
}

/// Where the line from `p` to `q` crosses the edge `a` to `b`, as its share of the way from
/// `p`, if it does: the caller bounds the share.
fn crossing(p: [f32; 2], q: [f32; 2], a: [f32; 2], b: [f32; 2]) -> Option<f32> {
    let (rx, rz) = (q[0] - p[0], q[1] - p[1]);
    let (sx, sz) = (b[0] - a[0], b[1] - a[1]);
    let denominator = rx * sz - rz * sx;
    if denominator == 0.0 {
        return None;
    }
    let (ax, az) = (a[0] - p[0], a[1] - p[1]);
    let t = (ax * sz - az * sx) / denominator;
    let u = (ax * rz - az * rx) / denominator;
    ((0.0..=1.0 + 1e-4).contains(&t) && (0.0..=1.0).contains(&u)).then_some(t)
}

/// Where the line at `z` crosses a lake's outline, in outline order. A sample is inside when an odd
/// number of crossings lie strictly to its right, just as for [`WaterShape::column`].
pub fn lake_crossings(outline: &[[f32; 2]], z: f32) -> impl Iterator<Item = f32> {
    crossings(outline.len(), |index| outline[index], z)
}

/// The river's rest height at each X along a row at `z`. Only sample within the river's
/// [bounds](WaterShape::bounds). A fall's foot can lie beyond this row, but its height here
/// depends only on the nearest stretch, so the row can discard distant ends of the river.
pub fn river_heights(points: &[RiverPoint], z: f32) -> impl Fn(f32) -> Option<f32> + '_ {
    let mut reaches = points.array_windows().enumerate().filter(|(_, [a, b])| {
        // Bound the interpolated endpoints as river_column rounds them, including at t = 1.
        let first = a.at[2];
        let last = first + (b.at[2] - first);
        let gap = (z - last.max(first)).max(last.min(first) - z).max(0.0);
        let end_width = a.width + (b.width - a.width);
        let radius = a.width.abs().max(end_width.abs()) * 0.5;
        gap * gap <= radius * radius
    });
    let near = match reaches.next() {
        Some((start, _)) => {
            let end = reaches.next_back().map_or(start, |(index, _)| index);
            &points[start..=end + 1]
        }
        None => &[],
    };
    move |x| river_column(near.len(), |i| near[i], x, z).map(|column| column.surface_y)
}

/// Whether `(x, z)` lies inside a polygon, by the crossings of a ray toward +X: an odd count is inside. A point
/// on an edge may count either way, the same way every time.
pub(crate) fn inside(count: usize, point: impl Fn(usize) -> [f32; 2], x: f32, z: f32) -> bool {
    crossings(count, point, z).fold(false, |odd, crossing| odd ^ (x < crossing))
}

fn crossings(count: usize, point: impl Fn(usize) -> [f32; 2], z: f32) -> impl Iterator<Item = f32> {
    let mut last = if count == 0 { [0.0; 2] } else { point(count - 1) };
    (0..count).filter_map(move |index| {
        let next = point(index);
        let previous = std::mem::replace(&mut last, next);
        ((previous[1] > z) != (next[1] > z))
            .then(|| previous[0] + (z - previous[1]) * (next[0] - previous[0]) / (next[1] - previous[1]))
    })
}

/// The surface and current over `(x, z)` from the river's stretch nearest it whose banks hold it, the first such
/// on a tie. A stretch reaches past its ends by half its width there, so its stretches join with no gap. Between
/// the ends of a steep stretch ([`river::stretch_falls`]) the column is a fall's ([`FallSheet`]): its sheet
/// ([`FALL_SHEET`] across, measured square to its surface along the stretch) and its foot, the end of the run of
/// steep stretches it's in. Past an end that joins another steep stretch (outside a bend in a fall) it is the fall's
/// too; past any other end, where a stretch's surface stands level at its end's height, it stands on its floor, as
/// along any other stretch.
fn river_column(count: usize, point: impl Fn(usize) -> RiverPoint, x: f32, z: f32) -> Option<WaterColumn> {
    if count < 2 {
        return None;
    }
    // The nearest stretch's distance, its column, and the point it runs to.
    let mut best: Option<(f32, WaterColumn, usize)> = None;
    let mut from = point(0);
    for index in 1..count {
        let to = point(index);
        let (ax, az) = (from.at[0], from.at[2]);
        let (dx, dz) = (to.at[0] - ax, to.at[2] - az);
        let length_squared = dx * dx + dz * dz;
        let along = ((x - ax) * dx + (z - az) * dz) / length_squared;
        // A stretch is at least `MIN_STRETCH` long, so `along` is a number.
        let t = along.clamp(0.0, 1.0);
        let (ox, oz) = (x - (ax + dx * t), z - (az + dz * t));
        let off_squared = ox * ox + oz * oz;
        let half_width = (from.width + (to.width - from.width) * t) * 0.5;
        if off_squared <= half_width * half_width && best.is_none_or(|(nearest, ..)| off_squared < nearest) {
            let surface_y = from.at[1] + (to.at[1] - from.at[1]) * t;
            let speed = from.speed + (to.speed - from.speed) * t;
            let length = length_squared.sqrt();
            let per_metre = speed / length;
            // A sheet `FALL_SHEET` thick square to a surface falling `drop` over `length` reaches this far under
            // it measured straight down. Its foot comes once the nearest stretch is known. Past an end the column is
            // the fall's still where the stretch on that side falls too (outside a bend in the fall, where both
            // stretches stop at their shared point).
            let falls_before =
                0.0 < along || index >= 2 && river::stretch_falls(point(index - 2).at, from.at);
            let falls_after =
                along < 1.0 || index + 1 < count && river::stretch_falls(to.at, point(index + 1).at);
            let sheet = (falls_before && falls_after && river::stretch_falls(from.at, to.at)).then(|| {
                let drop = from.at[1] - to.at[1];
                let reach = FALL_SHEET * (length_squared + drop * drop).sqrt() / length;
                FallSheet { reach, foot_y: 0.0, foot_flow: [0.0; 2] }
            });
            let column = WaterColumn { surface_y, flow: [dx * per_metre, dz * per_metre], sheet };
            best = Some((off_squared, column, index));
        }
        from = to;
    }
    let (_, mut column, to) = best?;
    if let Some(fall) = &mut column.sheet {
        // The fall runs on down every steep stretch after this one, by index with no allocation: its foot is the
        // last one's end.
        let mut foot = to;
        while foot + 1 < count && river::stretch_falls(point(foot).at, point(foot + 1).at) {
            foot += 1;
        }
        let (above, at) = (point(foot - 1), point(foot));
        let (dx, dz) = (at.at[0] - above.at[0], at.at[2] - above.at[2]);
        let per_metre = at.speed / (dx * dx + dz * dz).sqrt();
        fall.foot_y = at.at[1];
        fall.foot_flow = [dx * per_metre, dz * per_metre];
    }
    Some(column)
}

#[cfg(test)]
mod tests;
