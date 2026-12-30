//! A zone's props held to its geometry (M7 D3b), which its document can't see.
//!
//! **Each kind's shape fits its mesh.** The solver knows the shape and a player sees the mesh, so the box around one
//! is the box around the other to within [`FIT`], or [`FIT_SHARE`] of a small one, on every side. That's nearer than a
//! wall's collider is held to what stands for it ([`claims`](super::claims)): a prop lies on its shape, so a shape
//! that's too large floats and one that's too small sinks, in plain sight. The rounding of a barrel's ends is inside that box and isn't looked at.
//!
//! **Each prop starts clear and near what it rests on.** One that starts inside something is thrown out of it by the
//! solver's first step, and one with nothing under it falls out of the world, both unseen until someone plays the
//! zone. So a prop [`SINK`] or more inside the scenery or another prop is refused, and so is one with none of either
//! within [`REACH`] straight below it. Less than that is a hand-placed crate's own rounding, which the solver takes
//! up.
//!
//! The scenery is what the simulation stands bodies on: the World colliders with the trees' trunks, the terrain and
//! the ice. A mesh collider and the terrain are surfaces with no inside, so a prop wholly beneath one is found by
//! having nothing under it, if it is.
//!
//! These are yes or no, never bytes of a cook, so they're worked out in `f64`.

use std::fmt;
use std::path::Path;

use glam::{DVec3, Quat, Vec3};
use sapphire_assets::AssetId;
use sapphire_colliders::document::MIN_TRIANGLE_AREA;
use sapphire_colliders::{ColliderSet, CookedShape, Group};
use sapphire_math::det;
use sapphire_zone::terrain::{CookedTerrainField, SQUARE_TRIANGLES, metres};
use sapphire_zone::water::ice::{outline_triangles, river_ice};
use sapphire_zone::{PropKind, PropShape, WaterShape, WaterSurface, ZoneDocument, ZoneProp};

use super::{Prefab, ZoneCookError, ZonePlan, read_document};
use crate::meta::SourceAsset;
use crate::sources::Sources;

/// How far a side of a kind's shape may stand from its mesh's, in metres.
pub const FIT: f32 = 0.03;

/// The most that may be of how far the side is from the middle, which is less for one nearer than 30 cm.
pub const FIT_SHARE: f32 = 0.1;

/// How far inside something a prop may start, in metres.
pub const SINK: f64 = 0.01;

/// How far below a prop what it falls onto may be, in metres.
pub const REACH: f64 = 1.0;

/// Each kind file a zone's props name, in [`ZoneDocument::prop_kinds`]' order, with the field of the first prop
/// naming it: what a refusal of the file names.
pub fn kind_fields(document: &ZoneDocument) -> Vec<(String, &str)> {
    let first = |kind| document.props.iter().position(|prop| prop.kind == kind).expect("a prop names it");
    document.prop_kinds().into_iter().map(|kind| (format!("props[{}].kind", first(kind)), kind)).collect()
}

/// Each kind a zone's props name, in [`ZoneDocument::prop_kinds`]' order, read from the document's directory once and
/// checked as the runtime would, a refusal naming the first prop that names it.
pub fn kinds(zone: &Path, document: &ZoneDocument, files: &Sources) -> Result<Vec<PropKind>, ZoneCookError> {
    kind_fields(document)
        .into_iter()
        .map(|(field, kind)| {
            let problem = |what: String| ZoneCookError::invalid(field.clone(), format!("{kind:?} {what}"));
            let bytes = match read_document(zone, &field, kind, files) {
                Ok((_, bytes)) => bytes,
                Err(ZoneCookError::Read { source, .. }) => {
                    return Err(problem(format!("can't be read: {source}")));
                }
                Err(error) => return Err(error),
            };
            let text = String::from_utf8(bytes).map_err(|error| problem(format!("isn't UTF-8: {error}")))?;
            PropKind::from_ron(&text)
                .map_err(|error| problem(format!("doesn't read as a prop kind: {error}")))
        })
        .collect()
}

/// Holds a zone's props to its geometry (see the [module docs](self)), failing on the first that isn't right by its
/// field and its name. `kinds` is [`kinds`]', `colliders` the cooked set the simulation loads, if the zone has one,
/// and `source` finds an assembly of the tree.
pub fn check<'a>(
    plan: &ZonePlan,
    kinds: &[PropKind],
    colliders: Option<&[u8]>,
    source: impl Fn(AssetId) -> Option<&'a SourceAsset>,
    files: &Sources,
) -> Result<(), ZoneCookError> {
    let document = plan.document();
    for ((field, path), kind) in kind_fields(document).into_iter().zip(kinds) {
        let refused = |problem: String| ZoneCookError::invalid(field.clone(), format!("{path:?} {problem}"));
        let source = source(kind.mesh).ok_or_else(|| {
            refused(format!(
                "draws {}, which isn't an assembly of this content tree, so nothing can hold its shape to it",
                kind.mesh
            ))
        })?;
        let mesh = Prefab::read(source, &field, files)?.triangles(&field)?;
        fits(kind.shape, &mesh).map_err(refused)?;
    }

    let named = document.prop_kinds();
    let solids = |sunk: f64| -> Vec<Solid> {
        let solid = |prop: &ZoneProp| {
            let kind = named.iter().position(|&kind| kind == prop.kind).expect("a prop names it");
            Solid::prop(kinds[kind].shape, sunk, prop.position, prop.orientation())
        };
        document.props.iter().map(solid).collect()
    };
    // Of two that meet, one gives way, so that what's allowed between them is what's allowed between one and a wall.
    let (props, whole) = (solids(SINK), solids(0.0));
    let falls: Vec<Solid> = props.iter().map(|prop| prop.swept_down(REACH + SINK)).collect();
    let around = falls.iter().fold(Around::NOTHING, |around, fall| around.with(fall.around));
    let set = colliders
        .map(ColliderSet::from_cooked)
        .transpose()
        .map_err(|error| ZoneCookError::invalid("colliders", format!("it doesn't read: {error}")))?;
    let terrain = plan.terrain_field()?;
    let scenery = scenery(set.as_ref(), terrain.as_deref(), document, around);

    for (index, prop) in document.props.iter().enumerate() {
        let refused = |problem: String| {
            let problem = format!("prop `{}` {problem}", prop.name);
            ZoneCookError::invalid(format!("props[{index}].position"), problem)
        };
        let inside = |what: &dyn fmt::Display| {
            refused(format!("starts inside {what}, which would throw it out: move it clear, or onto a face"))
        };
        if let Some((part, _)) = scenery.iter().find(|(_, solid)| props[index].touches(solid)) {
            return Err(inside(part));
        }
        let meets = |other: usize| props[index].touches(&whole[other]) || props[other].touches(&whole[index]);
        if let Some(other) = (0..index).find(|&other| meets(other)) {
            return Err(inside(&format_args!("prop `{}`", document.props[other].name)));
        }
        let lands = scenery.iter().any(|(_, solid)| falls[index].touches(solid))
            || (0..props.len()).any(|other| other != index && falls[index].touches(&whole[other]));
        if !lands {
            return Err(refused(format!(
                "has nothing within {REACH} m under it, so it would fall out of the zone"
            )));
        }
    }
    Ok(())
}

/// Whether the box around `shape` is the one around `mesh`, both about their own origin, saying where it isn't.
fn fits(shape: PropShape, mesh: &[[Vec3; 3]]) -> Result<(), String> {
    let corners = || mesh.iter().flatten().copied();
    let Some(first) = corners().next() else { return Err("draws nothing".to_owned()) };
    let low = corners().fold(first, Vec3::min);
    let high = corners().fold(first, Vec3::max);
    let reach = match shape {
        PropShape::Box { half_extents } => Vec3::from(half_extents),
        PropShape::Sphere { radius } => Vec3::splat(radius),
        PropShape::Capsule { half_height, radius } => Vec3::new(radius, half_height + radius, radius),
    };
    for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
        for (side, drawn) in [("−", -low[axis]), ("+", high[axis])] {
            let fit = FIT.min(reach[axis] * FIT_SHARE);
            if (drawn - reach[axis]).abs() > fit {
                // To a tenth of a millimetre, since something thin may be off by less than one.
                let [shape, mesh, fit] = [reach[axis], drawn, fit].map(|metres| metres * 1000.0);
                return Err(format!(
                    "is a shape that ends {shape:.1} mm from its middle at {side}{name}, where its mesh ends at \
                     {mesh:.1} mm: they have to agree to {fit:.1} mm, and the mesh's origin is the shape's middle"
                ));
            }
        }
    }
    Ok(())
}

/// What of the scenery a prop can meet, for a refusal to name.
enum Part<'a> {
    Collider(&'a str),
    Terrain,
    Ice(&'a str),
}

impl fmt::Display for Part<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Collider(name) => write!(f, "collider `{name}`"),
            Self::Terrain => write!(f, "the terrain"),
            Self::Ice(name) => write!(f, "the ice of `{name}`"),
        }
    }
}

/// The scenery `around` the props, each piece of it convex.
fn scenery<'a>(
    set: Option<&'a ColliderSet>,
    terrain: Option<&CookedTerrainField>,
    document: &'a ZoneDocument,
    around: Around,
) -> Vec<(Part<'a>, Solid)> {
    let mut parts = Vec::new();
    let mut add = |part: Part<'a>, solid: Solid| {
        if solid.around.meets(&around) {
            parts.push((part, solid));
        }
    };
    let world = Group::World.mask().bits();
    for collider in set.into_iter().flat_map(|set| &set.colliders) {
        if collider.memberships & world == 0 {
            continue;
        }
        let (position, rotation) = (collider.position, Quat::from_array(collider.rotation));
        let part = || Part::Collider(&collider.name);
        match collider.shape {
            CookedShape::Box { half_extents } => {
                add(part(), Solid::cuboid(half_extents, position, rotation));
            }
            CookedShape::Sphere { radius } => {
                add(part(), Solid::capsule(0.0, radius, position, rotation));
            }
            CookedShape::Capsule { half_height, radius } => {
                add(part(), Solid::capsule(half_height, radius, position, rotation));
            }
            CookedShape::Mesh { mesh } => {
                let mesh = &set.expect("it's of the set").meshes[mesh as usize];
                for corners in &mesh.indices {
                    let corners = corners.map(|index| Vec3::from(mesh.vertices[index as usize]));
                    add(part(), Solid::placed(&corners, 0.0, position, rotation));
                }
            }
        }
    }
    if let Some(field) = terrain {
        for triangle in terrain_triangles(field, around) {
            add(Part::Terrain, Solid::triangle(triangle));
        }
    }
    for body in document.water.iter().filter(|body| body.surface == WaterSurface::Frozen) {
        let (vertices, faces) = match &body.shape {
            WaterShape::Lake { outline, height } => {
                let vertices = outline.iter().map(|&[x, z]| Vec3::new(x, *height, z)).collect();
                (vertices, outline_triangles(outline, MIN_TRIANGLE_AREA))
            }
            WaterShape::River { points } => river_ice(points, MIN_TRIANGLE_AREA),
            WaterShape::Ocean { .. } => continue,
        };
        for face in faces {
            add(Part::Ice(&body.name), Solid::triangle(face.map(|index| vertices[index as usize])));
        }
    }
    parts
}

/// The terrain's triangles in the squares `around` stands over, its holes left out, cut as the collision world's are.
fn terrain_triangles(field: &CookedTerrainField, around: Around) -> Vec<[Vec3; 3]> {
    let squares = field.side - 1;
    let size = squares as f32 * field.spacing;
    let mut triangles = Vec::new();
    for cell in &field.cells {
        let origin = cell.coord.map(|coord| coord as f32 * size);
        // The squares along one axis, one more each way than it covers.
        let span = |low: f64, high: f64, origin: f32| {
            let square = |at: f64| (at - f64::from(origin)) / f64::from(field.spacing);
            let first = (square(low).floor() - 1.0).clamp(0.0, f64::from(squares));
            let past = (square(high).ceil() + 1.0).clamp(0.0, f64::from(squares));
            first as u32..past as u32
        };
        let corner = |i: u32, j: u32| {
            let height = cell.heights[(j * field.side + i) as usize];
            Vec3::new(
                origin[0] + i as f32 * field.spacing,
                metres(height, field.height_min, field.height_max),
                origin[1] + j as f32 * field.spacing,
            )
        };
        for j in span(around.low.z, around.high.z, origin[1]) {
            for i in span(around.low.x, around.high.x, origin[0]) {
                let square = (j * squares + i) as usize;
                if cell.holes[square / 32] >> (square % 32) & 1 == 0 {
                    triangles.extend(
                        SQUARE_TRIANGLES.map(|triangle| triangle.map(|[di, dj]| corner(i + di, j + dj))),
                    );
                }
            }
        }
    }
    triangles
}

/// A box along the zone's axes.
#[derive(Clone, Copy, Debug)]
struct Around {
    low: DVec3,
    high: DVec3,
}

impl Around {
    const NOTHING: Self = Self { low: DVec3::INFINITY, high: DVec3::NEG_INFINITY };

    fn with(self, other: Self) -> Self {
        Self { low: self.low.min(other.low), high: self.high.max(other.high) }
    }

    fn meets(&self, other: &Self) -> bool {
        self.low.cmple(other.high).all() && other.low.cmple(self.high).all()
    }
}

/// Something convex: every point within `radius` of the hull of `core`.
#[derive(Debug)]
struct Solid {
    core: Vec<DVec3>,
    radius: f64,
    around: Around,
}

impl Solid {
    fn new(core: Vec<DVec3>, radius: f64) -> Self {
        let bare = core
            .iter()
            .fold(Around::NOTHING, |around, &point| around.with(Around { low: point, high: point }));
        let around = Around { low: bare.low - radius, high: bare.high + radius };
        Self { core, radius, around }
    }

    fn placed(core: &[Vec3], radius: f32, position: [f32; 3], rotation: Quat) -> Self {
        let position = Vec3::from(position).as_dvec3();
        let core =
            core.iter().map(|&point| position + det::quat_rotate(rotation, point).as_dvec3()).collect();
        Self::new(core, f64::from(radius))
    }

    fn cuboid(half_extents: [f32; 3], position: [f32; 3], rotation: Quat) -> Self {
        let corners: [Vec3; 8] = std::array::from_fn(|corner| {
            let side = |axis: usize| {
                if corner >> axis & 1 == 0 { -half_extents[axis] } else { half_extents[axis] }
            };
            Vec3::new(side(0), side(1), side(2))
        });
        Self::placed(&corners, 0.0, position, rotation)
    }

    /// Along its own Y. With no straight part it's a sphere.
    fn capsule(half_height: f32, radius: f32, position: [f32; 3], rotation: Quat) -> Self {
        Self::placed(&[Vec3::Y * half_height, Vec3::Y * -half_height], radius, position, rotation)
    }

    fn triangle(corners: [Vec3; 3]) -> Self {
        Self::new(corners.map(Vec3::as_dvec3).to_vec(), 0.0)
    }

    /// A prop smaller by `sunk` on every side, or by half where that would leave little of it: by [`SINK`], what it may
    /// not have in anything.
    fn prop(shape: PropShape, sunk: f64, position: [f32; 3], rotation: Quat) -> Self {
        let less = |extent: f32| extent - (sunk as f32).min(extent * 0.5);
        match shape {
            PropShape::Box { half_extents } => Self::cuboid(half_extents.map(less), position, rotation),
            PropShape::Sphere { radius } => Self::capsule(0.0, less(radius), position, rotation),
            PropShape::Capsule { half_height, radius } => {
                Self::capsule(half_height, less(radius), position, rotation)
            }
        }
    }

    /// Everything it passes through on its way `metres` straight down.
    fn swept_down(&self, metres: f64) -> Self {
        let below = self.core.iter().map(|&point| point - DVec3::Y * metres);
        Self::new(self.core.iter().copied().chain(below).collect(), self.radius)
    }

    fn touches(&self, other: &Self) -> bool {
        let reach = self.radius + other.radius + 1.0e-9;
        self.around.meets(&other.around) && apart_squared(&self.core, &other.core) <= reach * reach
    }
}

/// How far apart the hulls of `a` and `b` are, squared: none if they overlap. The Gilbert–Johnson–Keerthi walk over
/// the hull of every difference of the two, whose nearest point to the origin that is.
fn apart_squared(a: &[DVec3], b: &[DVec3]) -> f64 {
    let farthest = |points: &[DVec3], along: DVec3| {
        let further =
            |best: DVec3, &point: &DVec3| if point.dot(along) > best.dot(along) { point } else { best };
        points[1..].iter().fold(points[0], further)
    };
    let mut nearest = a[0] - b[0];
    let mut simplex = vec![nearest];
    // Each round comes nearer or stops, and so few corners take few of them.
    for _ in 0..128 {
        let squared = nearest.length_squared();
        let next = farthest(a, -nearest) - farthest(b, nearest);
        if squared < 1.0e-20 || squared - nearest.dot(next) <= 1.0e-12 * squared || simplex.contains(&next) {
            break;
        }
        simplex.push(next);
        let (kept, point) = nearest_in(&simplex);
        if kept.len() == 4 {
            // The origin is among them, and what's left of its distance is rounding, which may look like a way on.
            return 0.0;
        }
        if point.length_squared() >= squared {
            break;
        }
        (simplex, nearest) = (kept, point);
    }
    nearest.length_squared()
}

/// The point of the hull of `simplex`, at most four points, that's nearest the origin, and those it lies between.
/// Every face, edge and corner is tried in turn, which so few allow, so none is missed to rounding.
fn nearest_in(simplex: &[DVec3]) -> (Vec<DVec3>, DVec3) {
    let mut best: Option<(Vec<DVec3>, DVec3)> = None;
    for chosen in 1_u32..1 << simplex.len() {
        let part: Vec<DVec3> =
            (0..simplex.len()).filter(|index| chosen >> index & 1 == 1).map(|index| simplex[index]).collect();
        let Some(point) = foot(&part) else { continue };
        if best.as_ref().is_none_or(|(_, best)| point.length_squared() < best.length_squared()) {
            best = Some((part, point));
        }
    }
    best.expect("a corner alone always has one")
}

/// Where the origin falls square onto the flat through `part`, if that's within `part`.
fn foot(part: &[DVec3]) -> Option<DVec3> {
    let (&corner, others) = part.split_first()?;
    let edge = |index: usize| others.get(index).map_or(DVec3::ZERO, |&other| other - corner);
    let edges = [edge(0), edge(1), edge(2)];
    // How far along each edge: the edges' products by it make the corner's, with a 1 for an edge that isn't there.
    let mut rows = [DVec3::X, DVec3::Y, DVec3::Z];
    let mut wanted = DVec3::ZERO;
    for index in 0..others.len() {
        rows[index] = DVec3::from_array(edges.map(|other| edges[index].dot(other)));
        wanted[index] = -edges[index].dot(corner);
    }
    let volume = rows[0].dot(rows[1].cross(rows[2]));
    let scale: f64 = (0..3).map(|index| rows[index][index]).product();
    if volume <= 1.0e-12 * scale {
        // Points in line, or one twice: some of them alone say as much.
        return None;
    }
    let along = (rows[1].cross(rows[2]) * wanted.x
        + rows[2].cross(rows[0]) * wanted.y
        + rows[0].cross(rows[1]) * wanted.z)
        / volume;
    let within = along.cmpge(DVec3::ZERO).all() && along.element_sum() <= 1.0;
    within.then(|| corner + edges[0] * along.x + edges[1] * along.y + edges[2] * along.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f64 = 1.0e-6;

    fn block(half: f32, at: [f32; 3]) -> Solid {
        Solid::cuboid([half; 3], at, Quat::IDENTITY)
    }

    fn apart(a: &Solid, b: &Solid) -> f64 {
        apart_squared(&a.core, &b.core).sqrt()
    }

    #[test]
    fn how_far_apart_two_solids_are() {
        let unit = block(0.5, [0.0; 3]);
        // Face to face, edge to edge and corner to corner.
        assert!((apart(&unit, &block(0.5, [3.0, 0.2, -0.1])) - 2.0).abs() < TOLERANCE);
        assert!((apart(&unit, &block(0.5, [4.0, 5.0, 0.0])) - 5.0).abs() < TOLERANCE);
        assert!((apart(&unit, &block(0.5, [2.0, 3.0, 3.0])) - 3.0).abs() < TOLERANCE);
        // Overlapping, one wholly inside the other, and the same.
        for other in [block(0.5, [0.9, 0.9, 0.9]), block(0.1, [0.0, 0.1, 0.0]), block(0.5, [0.0; 3])] {
            assert!(apart(&unit, &other) < TOLERANCE, "{other:?}");
        }
        // A floor of two triangles 200 m across, whichever of them it's over.
        let floor = [[-100.0, -100.0], [100.0, 100.0], [100.0, -100.0], [-100.0, 100.0]]
            .map(|[x, z]: [f32; 2]| Vec3::new(x, -1.0, z));
        let floor = [[floor[0], floor[1], floor[2]], [floor[0], floor[3], floor[1]]].map(Solid::triangle);
        for at in [[40.0, 0.0, -3.0], [-40.0, 0.0, 3.0]] {
            let gap = floor.iter().map(|half| apart(&block(0.5, at), half)).fold(f64::INFINITY, f64::min);
            assert!((gap - 0.5).abs() < TOLERANCE, "{gap}");
        }
        // Turned an eighth about Y, a block's corner points along X.
        let turned =
            Solid::cuboid([0.5; 3], [0.0; 3], det::quat_from_axis_angle(Vec3::Y, 45_f32.to_radians()));
        let gap = apart(&turned, &block(0.5, [2.0, 0.0, 0.0]));
        assert!((gap - (1.5 - 0.5_f64.sqrt())).abs() < TOLERANCE, "{gap}");
    }

    /// Found by a review: rounding left a fall that goes right through the ground a hair short of it, and the walk went
    /// on past the four points it has room for.
    #[test]
    fn a_fall_through_sloping_ground_far_from_the_origin_meets_it() {
        let turn = Quat::from_xyzw(0.515_937_75, 0.345_505_45, -0.053_419_914, -0.782_036_1);
        let half = [0.864_250_84, 0.975_105_5, 0.680_830_84];
        let fall = Solid::cuboid(half, [-1.106_786_1, -0.239_906_86, 0.434_649_4], turn).swept_down(1.01);
        let ground = Solid::triangle([
            Vec3::new(-28.724_518, -24.004_826, -56.519_21),
            Vec3::new(-56.032_795, 9.681_421, 39.054_25),
            Vec3::new(17.812_82, -5.858_608_2, -13.940_101),
        ]);
        assert!(fall.touches(&ground));
    }

    /// Boxes and their falls against triangles and boxes, as anyone might place them and up to 2 km from the origin:
    /// whether two touch is what every axis that could part them says.
    #[test]
    fn touching_is_what_no_axis_parts() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut within = |low: f64, high: f64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            low + (high - low) * ((state >> 11) as f64 / (1_u64 << 53) as f64)
        };
        let axes_of =
            |turn: Quat| [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| det::quat_rotate(turn, axis).as_dvec3());
        let (mut met, mut apart) = (0, 0);
        for case in 0..60_000 {
            let mut point = |size: f64| DVec3::from_array([0; 3].map(|_| within(-size, size)));
            let place = point([0.0, 20.0, 200.0, 2000.0][case % 4]);
            let mut turn = || Quat::from_vec4(point(1.0).as_vec3().extend(0.3)).normalize();
            let (turned, other_turned) = (turn(), turn());
            let half = (point(0.7).abs() + 0.02).as_vec3().to_array();
            let mut solid = Solid::cuboid(half, (place + point(1.5)).as_vec3().to_array(), turned);
            // The ways the edges of the two run, which with their crosses give every axis there is.
            let mut edges = axes_of(turned).to_vec();
            if case % 2 == 0 {
                solid = solid.swept_down(REACH + SINK);
                edges.push(DVec3::Y);
            }
            let other = if case % 7 == 0 {
                edges.extend(axes_of(other_turned));
                let half = (point(10.0).abs() + 0.02).as_vec3().to_array();
                Solid::cuboid(half, (place + point(6.0)).as_vec3().to_array(), other_turned)
            } else {
                let size = [0.3, 3.0, 60.0, 500.0][case / 4 % 4];
                let corners = [0; 3].map(|_| (place + point(size)).as_vec3());
                let [a, b, c] = corners.map(Vec3::as_dvec3);
                edges.extend([b - a, c - b, a - c]);
                Solid::triangle(corners)
            };
            let span = |solid: &Solid, axis: DVec3| {
                let along = solid.core.iter().map(|corner| corner.dot(axis));
                along.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| (low.min(at), high.max(at)))
            };
            let mut gap = f64::NEG_INFINITY;
            for (index, one) in edges.iter().enumerate() {
                for other_edge in &edges[..index] {
                    let axis = one.normalize_or_zero().cross(other_edge.normalize_or_zero());
                    let Some(axis) = axis.try_normalize().filter(|_| axis.length() > 1.0e-7) else {
                        continue;
                    };
                    let ((low, high), (other_low, other_high)) = (span(&solid, axis), span(&other, axis));
                    gap = gap.max(other_low - high).max(low - other_high);
                }
            }
            // On the very edge either answer is right.
            if gap.abs() > 1.0e-5 {
                assert_eq!(
                    solid.touches(&other),
                    gap < 0.0,
                    "case {case}: {gap} m between {solid:?} and {other:?}"
                );
                *(if gap < 0.0 { &mut met } else { &mut apart }) += 1;
            }
        }
        assert!(met > 5_000 && apart > 5_000, "{met} touch and {apart} don't");
    }

    #[test]
    fn round_solids_touch_by_their_radius() {
        let lying = det::quat_from_axis_angle(Vec3::Z, 90_f32.to_radians());
        let barrel = Solid::capsule(0.5, 0.3, [0.0, 0.3, 0.0], lying);
        assert!((barrel.around.high.x - 0.8).abs() < TOLERANCE, "it lies along X: {:?}", barrel.around);
        assert!(barrel.touches(&block(0.5, [1.29, 0.3, 0.0])), "its round end");
        assert!(!barrel.touches(&block(0.5, [1.31, 0.3, 0.0])));
        assert!(barrel.touches(&Solid::capsule(0.0, 0.2, [0.4, 0.79, 0.0], Quat::IDENTITY)), "a ball on it");
        assert!(!barrel.touches(&Solid::capsule(0.0, 0.2, [0.4, 0.81, 0.0], Quat::IDENTITY)));
    }

    /// Resting on a face, against a wall or on each other is clear; a centimetre in isn't, and a small one is held
    /// to half its own size, so it isn't lost.
    #[test]
    fn a_prop_is_clear_until_it_sinks_past_the_allowance() {
        let ground = Solid::cuboid([10.0, 0.5, 10.0], [0.0, -0.5, 0.0], Quat::IDENTITY);
        let held = |shape, y| Solid::prop(shape, SINK, [0.0, y, 0.0], Quat::IDENTITY).touches(&ground);
        let shape = PropShape::Box { half_extents: [0.4; 3] };
        assert!(!held(shape, 0.4) && !held(shape, 0.391) && held(shape, 0.389));
        let ball = PropShape::Sphere { radius: 0.2 };
        assert!(!held(ball, 0.2) && !held(ball, 0.191) && held(ball, 0.189));
        let bead = PropShape::Sphere { radius: 0.004 };
        assert!(!held(bead, 0.004) && held(bead, 0.001));
    }

    /// What's beside a prop isn't under it, however close.
    #[test]
    fn a_fall_lands_only_on_whats_below() {
        let shape = PropShape::Box { half_extents: [0.4; 3] };
        let fall = |y: f32| Solid::prop(shape, SINK, [0.0, y, 0.0], Quat::IDENTITY).swept_down(REACH + SINK);
        let ground = Solid::cuboid([10.0, 0.5, 10.0], [0.0, -0.5, 0.0], Quat::IDENTITY);
        assert!(fall(0.4).touches(&ground) && fall(1.39).touches(&ground) && !fall(1.41).touches(&ground));
        let wall = Solid::cuboid([0.5, 10.0, 10.0], [0.9, 0.0, 0.0], Quat::IDENTITY);
        assert!(!fall(1.0).touches(&wall), "it stands against it");
    }

    #[test]
    fn a_shape_fits_a_mesh_of_its_size_about_the_same_middle() {
        let drawn = |low: [f32; 3], high: [f32; 3]| [[Vec3::from(low), Vec3::from(high), Vec3::from(low)]];
        let shape = PropShape::Box { half_extents: [0.4, 0.5, 0.6] };
        assert_eq!(fits(shape, &drawn([-0.4, -0.5, -0.6], [0.4, 0.5, 0.6])), Ok(()));
        assert_eq!(
            fits(shape, &drawn([-0.42, -0.48, -0.6], [0.38, 0.52, 0.6])),
            Ok(()),
            "within the allowance"
        );
        // Too tall, too small, and standing on its origin.
        for (low, high, side) in [
            ([-0.4, -0.5, -0.6], [0.4, 0.55, 0.6], "+Y"),
            ([-0.4, -0.5, -0.3], [0.4, 0.5, 0.6], "−Z"),
            ([-0.4, 0.0, -0.6], [0.4, 1.0, 0.6], "−Y"),
        ] {
            let problem = fits(shape, &drawn(low, high)).expect_err(side);
            assert!(problem.contains(side), "{problem}");
        }
        assert!(fits(shape, &[]).is_err_and(|problem| problem.contains("nothing")));
        // Of a cup 5 cm wide 3 cm would be more than half.
        let cup = drawn([-0.025; 3], [0.025; 3]);
        assert_eq!(fits(PropShape::Box { half_extents: [0.027; 3] }, &cup), Ok(()));
        let problem = fits(PropShape::Box { half_extents: [0.029; 3] }, &cup).expect_err("a tenth off");
        assert!(problem.contains("29.0 mm") && problem.contains("agree to 2.9 mm"), "{problem}");
        let barrel = PropShape::Capsule { half_height: 0.2, radius: 0.3 };
        assert_eq!(fits(barrel, &drawn([-0.3, -0.5, -0.3], [0.3, 0.5, 0.3])), Ok(()));
    }

    /// Only the squares under what's asked for, at their own heights, and none in a hole.
    #[test]
    fn terrain_is_cut_only_where_its_asked_for() {
        let side = 9_u32;
        let mut holes = vec![0; ((side - 1) * (side - 1)).div_ceil(32) as usize];
        holes[0] = 1;
        let cell = sapphire_zone::terrain::CookedFieldCell {
            coord: [-1, 0],
            heights: vec![0; (side * side) as usize],
            holes,
        };
        let field =
            CookedTerrainField { side, spacing: 1.0, height_min: 2.0, height_max: 9.0, cells: vec![cell] };
        let around = |low: [f64; 3], high: [f64; 3]| Around { low: low.into(), high: high.into() };
        let all = terrain_triangles(&field, around([-50.0; 3], [50.0; 3]));
        assert_eq!(all.len(), 2 * (64 - 1), "every square but the hole");
        assert!(all.iter().flatten().all(|corner| corner.y == 2.0 && corner.x <= 0.0 && corner.z >= 0.0));
        let some = terrain_triangles(&field, around([-1.5, 0.0, 6.2], [-1.2, 0.0, 6.4]));
        assert_eq!(some.len(), 2 * 9, "the one it's over, and one each way");
        assert!(terrain_triangles(&field, around([3.0, 0.0, 3.0], [4.0, 0.0, 4.0])).is_empty());
    }
}
