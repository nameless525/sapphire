//! What the viewport draws over a zone beside its objects' marks (M6 T11), each behind a toggle of the zone pane
//! ([`Shown`]): its navmesh as the editor's last cook made it, its colliders as their document reads now, and a mark
//! at each spawner, checkpoint, seed and patrol point the last cook refused. What's off draws nothing and reads
//! nothing.
//!
//! - **The navmesh** is the zone's `.snav` from the cook's packs, by the cooked zone's own reference to it
//!   ([`NavOutline::read`]), read once a cook and kept: each polygon outlined through its corners as
//!   `sapphire_nav::NavGraph` places them, a ground polygon's (a terrain's, M6 W12c) at the field's height under
//!   each corner, which is where the graph stands a point on it. A refused cook writes no packs, so the last good
//!   navmesh stays drawn and the pane says it's stale.
//! - **The colliders** are their document's as the editor has it, edits not saved included, cooked as a cook
//!   would ([`ColliderShapes::of`]): the ground [`crate::ground`] snaps to, every group drawn.
//! - **The refusals** are the last cook's ([`crate::cook::CookRefusal`], every one it holds) that are the zone's and
//!   name a place: a cross and a post there in debug draw, and a label at the post's top with its field and what
//!   the cook said ([`RefusalMark`]), which the viewport pane paints with egui over its image ([`paint_labels`]):
//!   the renderer draws only debug draw's lines. The zone pane lists the first few with their messages, and the
//!   problems pane has a row for each.
//!
//! **Nothing new on the GPU:** the marks and outlines are debug draw, which the zone's stage declares to the warm-up
//! already, and the labels are egui's own painting over the pane, which builds nothing. Debug draw keeps
//! [`THREAD_BUFFER`] calls a thread a frame and drops the rest, so the viewport draws in an order
//! (`crate::viewport::draw_zone`): the gizmo, the brush's disc (M6 T13b), the refusals, the objects' marks, then the
//! colliders and the navmesh in the room left, a whole collider or polygon at a time, counting what didn't fit
//! ([`OverlayDrawn`]) for the pane to say. Nothing is drawn past the room, so the calls dropped are counted here,
//! not lost to the ring.

use std::path::Path;
use std::sync::Arc;
#[cfg(test)]
use std::sync::{Mutex, MutexGuard, PoisonError};

use sapphire_assets::AssetId;
use sapphire_colliders::{ColliderDocument, CookedShape};
use sapphire_core::debug_draw::{self as dd, Color, Shape, Style, THREAD_BUFFER};
use sapphire_math::{Quat, Vec3};
use sapphire_nav::NavGraph;
use sapphire_navmesh::NavMesh;
use sapphire_zone::Zone;

use crate::cook::CookRefusal;
use crate::cooked::Cook;
use crate::gizmo::ViewCamera;
use crate::markers::Frustum;
use crate::water::RiverMarks;

/// The navmesh's outlines' color.
pub const NAVIGATION: Color = Color::rgb(60, 200, 255);
/// The colliders' color.
pub const COLLIDERS: Color = Color::rgb(190, 230, 60);
/// A refusal's mark's color, drawn over everything.
pub const REFUSED: Color = Color::rgb(255, 40, 40);

/// How far a refusal's cross reaches from its place, and how high its post stands, in metres.
const CROSS: f32 = 0.6;
const POST: f32 = 2.5;

/// Calls of debug draw a refusal's mark makes: one a shape ([`RefusalMark::shapes`]).
pub const MARK_CALLS: usize = 3;

/// Debug draw is one switch and one set of rings a process: a test of this crate that draws and collects holds
/// this for the whole of it, so another's `set_enabled` or `collect` can't land between its calls.
#[cfg(test)]
pub(crate) fn debug_draw_turn() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Which of the overlays the zone pane has on (M6 T11): all off at first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub navigation: bool,
    pub colliders: bool,
    pub refusals: bool,
}

/// A zone's navmesh, as outlines: each polygon's corners in order, where the graph stands them.
#[derive(Clone, Debug, PartialEq)]
pub struct NavOutline {
    corners: Vec<Vec3>,
    /// Where each polygon's corners start in `corners`, with one more at the end.
    starts: Vec<usize>,
    /// How many of its polygons are the ground's, outlined at the field's heights.
    ground: usize,
}

impl NavOutline {
    /// The outlines of `graph`'s polygons, a ground polygon's corners at `heights`' height under each where it has
    /// one (a hole has none, and keeps the polygon's plane, as the graph does).
    pub fn of_graph(graph: &NavGraph, heights: Option<&dyn Fn(f32, f32) -> Option<f32>>) -> Self {
        let mut corners = Vec::new();
        let mut starts = Vec::with_capacity(graph.polygon_count() + 1);
        let mut ground = 0;
        for polygon in 0..graph.polygon_count() as u32 {
            starts.push(corners.len());
            let on_ground = graph.is_ground(polygon);
            ground += usize::from(on_ground);
            corners.extend(graph.polygon(polygon).map(|corner| match heights {
                Some(heights) if on_ground => {
                    Vec3::new(corner.x, heights(corner.x, corner.z).unwrap_or(corner.y), corner.z)
                }
                _ => corner,
            }));
        }
        starts.push(corners.len());
        Self { corners, starts, ground }
    }

    /// The navmesh of the zone `zone` in `cook`, by the cooked zone's own reference to it, over its terrain's
    /// field if it has one: `None` if the cook has the zone and it has no navigation, `Err` if the cook hasn't
    /// the zone or what it holds doesn't read.
    pub fn read(cook: &Cook, zone: AssetId) -> Result<Option<Self>, String> {
        let bytes = cook.read_zone(zone)?.ok_or("the cook has no such zone: a save of it cooks one")?;
        let cooked = Zone::read(&bytes).map_err(|error| format!("the cooked zone doesn't read: {error}"))?;
        let Some(navigation) = cooked.simulation.navigation.as_ref() else { return Ok(None) };
        let id = *navigation;
        let mesh = cook.read(id)?.ok_or("the cook has the zone but not its navmesh")?;
        let mesh =
            NavMesh::read(&mesh).map_err(|error| format!("the cooked navmesh doesn't read: {error}"))?;
        let graph = NavGraph::new(mesh);
        let outline = match cooked.simulation.terrain.as_ref() {
            Some(field) => Self::of_graph(&graph, Some(&|x, z| field.height_at(x, z))),
            None => Self::of_graph(&graph, None),
        };
        Ok(Some(outline))
    }

    /// How many polygons it outlines: the `.snav`'s, as `NavGraph::polygon_count` counts them.
    #[must_use]
    pub fn polygon_count(&self) -> usize {
        self.starts.len() - 1
    }

    /// How many of them are the ground's.
    #[must_use]
    pub const fn ground_polygons(&self) -> usize {
        self.ground
    }

    /// How many lines outline them all: a call of debug draw each.
    #[must_use]
    pub fn lines(&self) -> usize {
        self.corners.len()
    }

    /// Polygon `polygon`'s corners, in order.
    #[must_use]
    pub fn polygon(&self, polygon: usize) -> &[Vec3] {
        &self.corners[self.starts[polygon]..self.starts[polygon + 1]]
    }
}

/// A zone's colliders as debug draw's shapes: each collider's, a mesh's as its triangles' edges.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColliderShapes {
    colliders: Vec<Vec<Shape>>,
}

impl ColliderShapes {
    /// `document`'s colliders, cooked as a cook cooks them (so a rotation is the one a body meets), or why they
    /// don't cook.
    pub fn of(document: &ColliderDocument) -> Result<Self, String> {
        if document.colliders.is_empty() {
            return Ok(Self::default());
        }
        let set = document.cook().map_err(|error| error.to_string())?;
        let colliders = set
            .colliders
            .iter()
            .map(|collider| {
                let (at, turn) = (Vec3::from(collider.position), Quat::from_array(collider.rotation));
                match collider.shape {
                    CookedShape::Box { half_extents } => {
                        vec![Shape::OrientedBox {
                            center: at,
                            half_extents: Vec3::from(half_extents),
                            rotation: turn,
                        }]
                    }
                    CookedShape::Sphere { radius } => vec![Shape::Sphere { center: at, radius }],
                    CookedShape::Capsule { half_height, radius } => {
                        let along = turn * Vec3::Y * half_height;
                        vec![Shape::Capsule { from: at - along, to: at + along, radius }]
                    }
                    CookedShape::Mesh { mesh } => {
                        let Some(mesh) = set.meshes.get(mesh as usize) else { return Vec::new() };
                        let point = |index: u32| {
                            mesh.vertices.get(index as usize).map(|vertex| at + turn * Vec3::from(*vertex))
                        };
                        let mut edges = Vec::with_capacity(mesh.indices.len() * 3);
                        for triangle in &mesh.indices {
                            let corners: Option<Vec<Vec3>> =
                                triangle.iter().map(|index| point(*index)).collect();
                            let Some(corners) = corners else { continue };
                            for side in 0..3 {
                                edges.push(Shape::Line { from: corners[side], to: corners[(side + 1) % 3] });
                            }
                        }
                        edges
                    }
                }
            })
            .collect();
        Ok(Self { colliders })
    }

    /// How many colliders it draws.
    #[must_use]
    pub fn count(&self) -> usize {
        self.colliders.len()
    }
}

/// A point of the zone the last cook refused, where it stands, with what the cook said.
#[derive(Clone, Debug, PartialEq)]
pub struct RefusalMark {
    /// Its field of the zone document, as the cook names it: `spawners[2]`, `splines[0].points[3]`.
    pub field: Option<String>,
    /// What the cook said, a line a cause.
    pub message: String,
    /// Where the document had it when the cook read it.
    pub place: Vec3,
    /// What its label says: its field, and the cook's reason for it, the last line of the message after the place
    /// it names (`spawners[1]: isn't on the navmesh`). Made once, with the mark.
    pub label: String,
}

impl RefusalMark {
    /// Each refusal of `refusal` that is of the source `is_zone` says is the zone's and names a place, in the
    /// refusal's order.
    pub fn of(refusal: &CookRefusal, is_zone: impl Fn(&Path) -> bool) -> Vec<Self> {
        refusal
            .all()
            .filter(|refused| refused.source.as_deref().is_some_and(&is_zone))
            .filter_map(|refused| {
                let place = Vec3::from(refused.place?);
                let label = label_of(refused.field.as_deref(), &refused.message);
                place.is_finite().then_some(Self {
                    field: refused.field,
                    message: refused.message,
                    place,
                    label,
                })
            })
            .collect()
    }

    /// Where its label stands: the top of its post.
    #[must_use]
    pub fn label_at(&self) -> Vec3 {
        self.place + Vec3::Y * POST
    }

    /// What marks it: a cross on its place and a post up from it.
    #[must_use]
    pub fn shapes(&self) -> [Shape; MARK_CALLS] {
        let at = self.place;
        [
            Shape::Line { from: at - Vec3::X * CROSS, to: at + Vec3::X * CROSS },
            Shape::Line { from: at - Vec3::Z * CROSS, to: at + Vec3::Z * CROSS },
            Shape::Arrow { from: at + Vec3::Y * POST, to: at },
        ]
    }
}

/// A refusal's label: `field`, and the reason the last line of `message` gives after the place it names, up to
/// its own colon.
fn label_of(field: Option<&str>, message: &str) -> String {
    let headline = message.lines().last().unwrap_or_default();
    let reason = headline.rsplit_once("] ").map_or(headline, |(_, after)| after);
    let reason = reason.split(':').next().unwrap_or(reason).trim();
    match field {
        Some(field) => format!("{field}: {reason}"),
        None => reason.to_owned(),
    }
}

/// Paints each of `marks`' labels at the top of its post, as `camera` shows it in `rect`, with egui over the pane's
/// image, and says how many it painted: one behind the eye or outside `rect` isn't. `camera` is the one the last
/// frame drew with, so while the view turns a label trails its post by that frame, and catches up when it stops.
pub fn paint_labels(
    painter: &egui::Painter,
    camera: &ViewCamera,
    rect: egui::Rect,
    marks: &[RefusalMark],
) -> usize {
    let color = egui::Color32::from_rgb(REFUSED.r, REFUSED.g, REFUSED.b);
    let painter = painter.with_clip_rect(rect);
    let font = egui::FontId::proportional(12.0);
    let mut painted = 0;
    for mark in marks {
        let Some(at) = camera.to_screen(mark.label_at(), rect).filter(|at| rect.contains(*at)) else {
            continue;
        };
        let galley = painter.layout_no_wrap(mark.label.clone(), font.clone(), color);
        let place = egui::Align2::CENTER_BOTTOM.anchor_size(at, galley.size());
        painter.rect_filled(place.expand(2.0), 2.0, egui::Color32::from_black_alpha(160));
        painter.galley(place.min, galley, color);
        painted += 1;
    }
    painted
}

/// What the viewport draws over a zone (see the [module docs](self)): what's on, as the editor has it. Two are the
/// same when they hold the same reads and the same refusals.
#[derive(Clone, Debug, Default)]
pub struct ZoneOverlay {
    pub navigation: Option<Arc<NavOutline>>,
    pub colliders: Option<Arc<ColliderShapes>>,
    pub refused: Arc<Vec<RefusalMark>>,
    /// The rivers' cooked readings (M6 H7, [`crate::water::RiverMarks`]), while the water pane has them on.
    pub rivers: Option<Arc<RiverMarks>>,
}

impl PartialEq for ZoneOverlay {
    fn eq(&self, other: &Self) -> bool {
        same(&self.navigation, &other.navigation)
            && same(&self.colliders, &other.colliders)
            && self.refused == other.refused
            && same(&self.rivers, &other.rivers)
    }
}

/// Whether two reads are the same read.
fn same<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// What a frame drew of an overlay, and what didn't fit in debug draw's room for the thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OverlayDrawn {
    pub polygons: usize,
    pub polygons_dropped: usize,
    pub colliders: usize,
    pub colliders_dropped: usize,
    pub refusals: usize,
    /// The zone's objects' marks drawn (M6 T12).
    pub marks: usize,
    /// Colliders, polygons and refusals the view didn't show, so not drawn (M6 T12).
    pub culled: usize,
    /// The rivers' marks drawn (M6 H7), a call each.
    pub rivers: usize,
}

impl ZoneOverlay {
    /// Whether it draws nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.navigation.is_none()
            && self.colliders.is_none()
            && self.refused.is_empty()
            && self.rivers.is_none()
    }

    /// Draws the refusals' marks, over everything, those some of which `view` shows if there's one (M6 T12), and
    /// says how many calls of debug draw that was.
    pub fn draw_refusals(&self, drawn: &mut OverlayDrawn, view: Option<&Frustum>) -> usize {
        if !dd::enabled() {
            return 0;
        }
        for mark in self.refused.iter() {
            let shapes = mark.shapes();
            if !view.is_none_or(|view| shapes.iter().any(|shape| view.shows(shape))) {
                drawn.culled += 1;
                continue;
            }
            for shape in shapes {
                dd::shape(shape, Style::new(REFUSED).on_top());
            }
            drawn.refusals += 1;
        }
        drawn.refusals * MARK_CALLS
    }

    /// Draws the colliders, then the navmesh, a whole collider or polygon at a time while its calls fit in what's
    /// left of the thread's [`THREAD_BUFFER`] after `used` calls this frame, counting those that don't; with a
    /// `view`, only those some of which it shows (M6 T12).
    pub fn draw_rest(&self, mut used: usize, drawn: &mut OverlayDrawn, view: Option<&Frustum>) {
        if !dd::enabled() {
            return;
        }
        let mut fits = |calls: usize| {
            let fit = used + calls <= THREAD_BUFFER;
            used += if fit { calls } else { 0 };
            fit
        };
        // The rivers' marks first (M6 H7): a few calls a river, over what they mark.
        if let Some(rivers) = &self.rivers {
            drawn.rivers = rivers.draw(&mut fits);
        }
        if let Some(colliders) = &self.colliders {
            for shapes in &colliders.colliders {
                if !view.is_none_or(|view| shapes.iter().any(|shape| view.shows(shape))) {
                    drawn.culled += 1;
                    continue;
                }
                if !fits(shapes.len()) {
                    drawn.colliders_dropped += 1;
                    continue;
                }
                for shape in shapes {
                    dd::shape(*shape, Style::new(COLLIDERS));
                }
                drawn.colliders += 1;
            }
        }
        if let Some(outline) = &self.navigation {
            for polygon in 0..outline.polygon_count() {
                let corners = outline.polygon(polygon);
                if !view.is_none_or(|view| shows_points(view, corners)) {
                    drawn.culled += 1;
                    continue;
                }
                if !fits(corners.len()) {
                    drawn.polygons_dropped += 1;
                    continue;
                }
                for (at, corner) in corners.iter().enumerate() {
                    let next = corners[(at + 1) % corners.len()];
                    dd::line(*corner, next, Style::new(NAVIGATION));
                }
                drawn.polygons += 1;
            }
        }
    }
}

/// Whether any of the outline through `points` may show in `view`: the ball about their box.
fn shows_points(view: &Frustum, points: &[Vec3]) -> bool {
    let Some((&first, rest)) = points.split_first() else { return false };
    let (min, max) = rest.iter().fold((first, first), |(min, max), at| (min.min(*at), max.max(*at)));
    view.holds((min + max) * 0.5, min.distance(max) * 0.5)
}

#[cfg(test)]
mod tests {
    use sapphire_colliders::{ColliderEntry, ColliderShape, Group, Rotation};
    use sapphire_navmesh::NO_NEIGHBOUR;

    use super::*;

    /// Two unit squares side by side, the second flagged the ground's.
    fn two_squares() -> NavGraph {
        let mut mesh =
            NavMesh { cell_size: 1.0, cell_height: 1.0, polygon_starts: vec![0], ..NavMesh::default() };
        for square in 0..2 {
            let first = mesh.vertices.len() as u32;
            mesh.vertices.extend([[square, 0, 0], [square, 0, 1], [square + 1, 0, 1], [square + 1, 0, 0]]);
            mesh.corners.extend([first, first + 1, first + 2, first + 3]);
            mesh.neighbours.extend([NO_NEIGHBOUR; 4]);
            mesh.polygon_starts.push(mesh.corners.len() as u32);
            mesh.set_ground(square as usize, square == 1);
        }
        let cooked = mesh.to_cooked().expect("writes");
        NavGraph::new(NavMesh::read(&cooked).expect("reads"))
    }

    /// Each polygon is outlined through its corners, a ground polygon's at the field's height under each and the
    /// rest on their planes; and a hole in the field leaves the plane's.
    #[test]
    fn a_ground_polygon_is_outlined_at_the_fields_heights() {
        let graph = two_squares();
        let rising = |x: f32, z: f32| (x < 1.9).then_some(x + z);
        let outline = NavOutline::of_graph(&graph, Some(&rising));
        assert_eq!((outline.polygon_count(), outline.ground_polygons(), outline.lines()), (2, 1, 8));
        assert!(outline.polygon(0).iter().all(|corner| corner.y == 0.0), "not the ground's: its plane");
        let heights: Vec<f32> = outline.polygon(1).iter().map(|corner| corner.y).collect();
        assert_eq!(heights, [1.0, 2.0, 0.0, 0.0], "the field's, and the plane's over its hole past x 1.9");
        assert_eq!(NavOutline::of_graph(&graph, None).polygon(1)[1].y, 0.0, "no field: the plane");
    }

    /// Only what fits the thread's room draws, a whole polygon at a time, and the rest is counted: what's drawn
    /// and what's counted come to the navmesh's polygons.
    #[test]
    fn what_doesnt_fit_the_threads_room_is_counted_not_drawn() {
        let _turn = debug_draw_turn();
        dd::set_enabled(true);
        let overlay = ZoneOverlay {
            navigation: Some(Arc::new(NavOutline::of_graph(&two_squares(), None))),
            ..ZoneOverlay::default()
        };
        let mut collector = dd::Collector::new();
        let mut list = dd::DebugDrawList::default();
        collector.collect(0.0, &mut list);
        let mut drawn = OverlayDrawn::default();
        overlay.draw_rest(THREAD_BUFFER - 6, &mut drawn, None);
        collector.collect(0.0, &mut list);
        assert_eq!((drawn.polygons, drawn.polygons_dropped), (1, 1));
        assert_eq!((list.lines.len(), list.stats.dropped), (4, 0), "{:?}", list.stats);
        let mut drawn = OverlayDrawn::default();
        overlay.draw_rest(0, &mut drawn, None);
        collector.collect(0.0, &mut list);
        assert_eq!((drawn.polygons, drawn.polygons_dropped, list.lines.len()), (2, 0, 8));
        // A view straight down on X from -1 to 0.5 (M6 T12) shows the first square and not the second, which isn't
        // drawn and takes none of the room.
        let (middle, half) = (-0.25, 0.75);
        let view = sapphire_math::Mat4::from_cols(
            sapphire_math::Vec4::new(1.0 / half, 0.0, 0.0, 0.0),
            sapphire_math::Vec4::ZERO,
            sapphire_math::Vec4::new(0.0, 1.0, 0.0, 0.0),
            sapphire_math::Vec4::new(-middle / half, -0.5, 0.5, 1.0),
        );
        let mut drawn = OverlayDrawn::default();
        overlay.draw_rest(THREAD_BUFFER - 4, &mut drawn, Some(&Frustum::of(view)));
        collector.collect(0.0, &mut list);
        assert_eq!((drawn.polygons, drawn.polygons_dropped, drawn.culled), (1, 0, 1));
        assert_eq!(list.lines.len(), 4);
        dd::set_enabled(false);
    }

    /// A collider is drawn as the shape a body meets, turned as the cook turns it; a refusal is marked only where
    /// it's the zone's and names a place.
    #[test]
    fn colliders_draw_as_their_shapes_and_refusals_mark_their_places() {
        let entry = |name: &str, shape: ColliderShape| ColliderEntry {
            name: name.to_owned(),
            shape,
            position: [1.0, 2.0, 3.0],
            rotation: Rotation::AxisAngle { axis: [0.0, 0.0, 1.0], degrees: 90.0 },
            groups: vec![Group::World],
        };
        let document = ColliderDocument {
            colliders: vec![
                entry("a", ColliderShape::Box { half_extents: [1.0, 0.5, 2.0] }),
                entry("b", ColliderShape::Capsule { half_height: 1.0, radius: 0.25 }),
            ],
        };
        let shapes = ColliderShapes::of(&document).expect("cooks");
        assert_eq!(shapes.count(), 2);
        let Shape::Capsule { from, to, .. } = shapes.colliders[1][0] else {
            panic!("{:?}", shapes.colliders[1])
        };
        assert!(
            (from - Vec3::new(2.0, 2.0, 3.0)).length() < 1e-5
                && (to - Vec3::new(0.0, 2.0, 3.0)).length() < 1e-5
        );

        let refusal = CookRefusal {
            source: Some("zones/a.zone.ron".into()),
            field: Some("spawners[1]".to_owned()),
            message: "off".to_owned(),
            place: Some([20.0, 0.0, 0.0]),
            further: vec![
                crate::cook::Refused {
                    source: Some("zones/a.zone.ron".into()),
                    field: Some("splines[0].points[1]".to_owned()),
                    message: "far".to_owned(),
                    place: Some([5.0, 0.0, 5.0]),
                },
                crate::cook::Refused {
                    source: Some("zones/b.zone.ron".into()),
                    field: Some("spawners[0]".to_owned()),
                    message: "another zone's".to_owned(),
                    place: Some([0.0; 3]),
                },
            ],
        };
        let marks = RefusalMark::of(&refusal, |path| path == Path::new("zones/a.zone.ron"));
        let fields: Vec<_> = marks.iter().map(|mark| (mark.field.as_deref(), mark.place)).collect();
        assert_eq!(
            fields,
            [
                (Some("spawners[1]"), Vec3::new(20.0, 0.0, 0.0)),
                (Some("splines[0].points[1]"), Vec3::new(5.0, 0.0, 5.0))
            ]
        );
        assert!(RefusalMark::of(&CookRefusal::general("no place"), |_| true).is_empty());
        assert_eq!(marks[0].label, "spawners[1]: off", "made with the mark");
    }

    /// A label paints where its post's top shows, and not behind the eye or off the pane.
    #[test]
    fn a_label_paints_where_its_post_shows_and_nowhere_else() {
        let camera = ViewCamera::of(&sapphire_render::CameraData::look_at(
            Vec3::new(0.0, 5.0, 10.0),
            Vec3::ZERO,
            Vec3::Y,
            0.8,
            1.5,
            0.1,
        ));
        let mark = |x: f32, z: f32| RefusalMark {
            field: Some("spawners[0]".to_owned()),
            message: "off".to_owned(),
            place: Vec3::new(x, 0.0, z),
            label: "spawners[0]: off".to_owned(),
        };
        let marks = [mark(0.0, 0.0), mark(1.0, -2.0), mark(0.0, 30.0), mark(500.0, 0.0)];
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 400.0));
        let context = egui::Context::default();
        let mut painted = 0;
        let input = egui::RawInput { screen_rect: Some(rect.expand(200.0)), ..egui::RawInput::default() };
        let mut output = context.run_ui(input, |ui| {
            painted = paint_labels(ui.painter(), &camera, rect, &marks);
        });
        output.textures_delta.clear();
        assert_eq!(painted, 2, "the two in front of the eye and in the pane");
        for shape in &output.shapes {
            if matches!(shape.shape, egui::Shape::Text(_) | egui::Shape::Rect(_)) {
                assert!(rect.contains_rect(shape.clip_rect), "label clipped to the image");
            }
        }
        // What was painted: each label's text, on a dark box, its bottom at its post's top.
        let texts: Vec<(String, egui::Rect)> = (output.shapes.iter())
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.visual_bounding_rect())),
                _ => None,
            })
            .collect();
        let boxes =
            (output.shapes.iter()).filter(|clipped| matches!(clipped.shape, egui::Shape::Rect(_))).count();
        assert_eq!((texts.len(), boxes), (2, 2), "a text and its box a label");
        assert!(texts.iter().all(|(text, _)| text == "spawners[0]: off"));
        let post = camera.to_screen(marks[0].label_at(), rect).expect("in front");
        let (_, first) = &texts[0];
        assert!(
            (first.center().x - 300.0).abs() < 1.0 && (post.x - 300.0).abs() < 1e-3,
            "{first:?} {post:?}"
        );
        assert!((first.bottom() - post.y).abs() < 2.0, "its bottom on the post's top: {first:?} {post:?}");
        let foot = camera.to_screen(marks[0].place, rect).expect("in front");
        assert!(first.bottom() < foot.y, "above the post's foot");
    }
}
