//! What a zone holds, drawn and picked (M6 T9a): each object of a zone document as an editor shows it, with the
//! debug draws that mark it in the viewport and the handles a click or a box picks it by.
//!
//! An object is one entry of one of the document's lists, named by a keyed path (M6 T8a): a placement, an
//! instance, a light, an atmosphere volume or a wind volume by its ID (`instances["3fa91c07"]`), every other by its
//! name (`spawners["player_start"]`). A part of an entry that stands somewhere of its own is an object too: a reflection
//! probe's parallax box (`reflections["hall"].parallax`) and the probe a cook places over a water body that names
//! none (`water["pond"].probe`). [`ZoneObjects::of`] makes them all from a document, in [`ObjectKind::ALL`]'s order
//! and each list's own, once a revision of it: what the viewport draws, what the [pick index](crate::pick) is
//! built over and what the zone pane lists.
//!
//! Markers are lines through the stage's debug draws, which the viewport's stage builds at its stand
//! ([`crate::viewport::stand_zone_stage`]), so marking a zone builds no pipeline. A placement is drawn as its
//! prefab's shape and has no marker of its own; the sea is everywhere and has no place, so it has neither marker
//! nor handle; an exit is marked over the trigger that is its door, and has no place without one. An object with
//! no place (the sea, an exit with no door, a spline or a lake with no points) is still an object, which the pane
//! lists and the Properties pane edits; only a click or a box can't find it.
//!
//! **A kind is added in one place:** a variant of [`ObjectKind`] (its name, color and list) and its arm in
//! [`ZoneObjects::of`], which says where its handles are and what it draws. The kinds whose packages haven't
//! landed (fog volumes, ambience emitters) each become one of those, as placed effects did (M6 N9). What the cook makes
//! of a zone's navigation, its colliders and its refusals are drawn beside these, in [`crate::overlay`] (M6 T11).

use std::f32::consts::TAU;
use std::sync::Arc;

use sapphire_core::debug_draw::{self as dd, Color, Shape, Style};
use sapphire_document::{PropertyPath, Step};
use sapphire_math::{Mat4, Quat, Vec3, Vec4};
use sapphire_zone::{LightShape, Volume, WaterShape, WindKind, ZoneDocument, ZoneShape};

/// How far over the top of its door's volume an exit's mark stands, in metres.
const EXIT_LIFT: f32 = 1.0;
/// How large a mark of a point is: an instance's box, a light's or a probe's ball, in metres.
const POINT_SIZE: f32 = 0.25;
/// How far a wind volume's marks of its air reach, as a share of its radius.
const WIND_MARK: f32 = 0.6;
/// How many lines an ellipse of an ellipsoid takes: debug draw has no ellipse, so each is a call of its own, and a
/// zone of many costs that many calls of its thread's buffer.
const ELLIPSE_SEGMENTS: usize = 12;

/// What an object of a zone is: which list it's of, and how it's marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectKind {
    Placement,
    Instance,
    Light,
    ReflectionProbe,
    /// A reflection probe's parallax box.
    ReflectionBox,
    Trigger,
    Checkpoint,
    Spawner,
    Spline,
    Exit,
    AtmosphereVolume,
    WeatherRegion,
    /// A sphere of local air (M6 Y1b): a draught, a vortex or a burst.
    WindVolume,
    WaterBody,
    /// The probe a cook places over a water body that names none.
    WaterProbe,
    Room,
    /// Someone of the zone's ambient characters standing in one place (M5 C10).
    AmbientPost,
    /// A line the zone's ambient characters walk (M5 C10).
    AmbientWalk,
    /// One of its placed effects (M6 N9), which the world's own effects play.
    Effect,
}

impl ObjectKind {
    /// Every kind, in the order the pane lists them.
    pub const ALL: [Self; 19] = [
        Self::Placement,
        Self::Instance,
        Self::Light,
        Self::ReflectionProbe,
        Self::ReflectionBox,
        Self::Trigger,
        Self::Checkpoint,
        Self::Spawner,
        Self::Spline,
        Self::Exit,
        Self::AtmosphereVolume,
        Self::WeatherRegion,
        Self::WindVolume,
        Self::WaterBody,
        Self::WaterProbe,
        Self::Room,
        Self::AmbientPost,
        Self::AmbientWalk,
        Self::Effect,
    ];

    /// What the pane calls a list of them.
    #[must_use]
    pub const fn plural(self) -> &'static str {
        match self {
            Self::Placement => "Placements",
            Self::Instance => "Instances",
            Self::Light => "Lights",
            Self::ReflectionProbe => "Reflection probes",
            Self::ReflectionBox => "Reflection boxes",
            Self::Trigger => "Triggers",
            Self::Checkpoint => "Checkpoints",
            Self::Spawner => "Spawners",
            Self::Spline => "Splines",
            Self::Exit => "Exits",
            Self::AtmosphereVolume => "Atmosphere volumes",
            Self::WeatherRegion => "Weather regions",
            Self::WindVolume => "Wind volumes",
            Self::WaterBody => "Water",
            Self::WaterProbe => "Water probes",
            Self::Room => "Rooms",
            Self::AmbientPost => "Ambient posts",
            Self::AmbientWalk => "Ambient walks",
            Self::Effect => "Effects",
        }
    }

    /// What the history calls one of them, for a step that changes it.
    #[must_use]
    pub const fn singular(self) -> &'static str {
        match self {
            Self::Placement => "a placement",
            Self::Instance => "an instance",
            Self::Light => "a light",
            Self::ReflectionProbe => "a reflection probe",
            Self::ReflectionBox => "a reflection box",
            Self::Trigger => "a trigger",
            Self::Checkpoint => "a checkpoint",
            Self::Spawner => "a spawner",
            Self::Spline => "a spline",
            Self::Exit => "an exit",
            Self::AtmosphereVolume => "an atmosphere volume",
            Self::WeatherRegion => "a weather region",
            Self::WindVolume => "a wind volume",
            Self::WaterBody => "a water body",
            Self::WaterProbe => "a water probe",
            Self::Room => "a room",
            Self::AmbientPost => "an ambient post",
            Self::AmbientWalk => "an ambient walk",
            Self::Effect => "an effect",
        }
    }

    /// Whether it stands where its `at` says, as a placement and an instance do, rather than its `position`.
    #[must_use]
    pub const fn is_placed(self) -> bool {
        matches!(self, Self::Placement | Self::Instance)
    }

    /// The document's list it's an entry of, or a part of an entry of.
    #[must_use]
    pub const fn list(self) -> &'static str {
        match self {
            Self::Placement => "placements",
            Self::Instance => "instances",
            Self::Light => "lights",
            Self::ReflectionProbe | Self::ReflectionBox => "reflections",
            Self::Trigger => "triggers",
            Self::Checkpoint => "checkpoints",
            Self::Spawner => "spawners",
            Self::Spline => "splines",
            Self::Exit => "exits",
            Self::AtmosphereVolume => "volumes",
            Self::WeatherRegion => "weather_plan",
            Self::WindVolume => "wind_volumes",
            Self::WaterBody | Self::WaterProbe => "water",
            Self::Room => "rooms",
            Self::AmbientPost | Self::AmbientWalk => "ambient",
            Self::Effect => "effects",
        }
    }

    /// The color its marks are drawn in, when it isn't selected.
    #[must_use]
    pub const fn color(self) -> Color {
        match self {
            Self::Placement => Color::WHITE,
            Self::Instance => Color::rgb(200, 200, 200),
            Self::Light => Color::YELLOW,
            Self::ReflectionProbe => Color::CYAN,
            Self::ReflectionBox => Color::rgb(40, 150, 160),
            Self::Trigger => Color::ORANGE,
            Self::Checkpoint => Color::GREEN,
            Self::Spawner => Color::RED,
            Self::Spline => Color::MAGENTA,
            Self::Exit => Color::rgb(255, 120, 200),
            Self::AtmosphereVolume => Color::rgb(150, 120, 255),
            Self::WeatherRegion => Color::rgb(170, 210, 255),
            Self::WindVolume => Color::rgb(200, 240, 230),
            Self::WaterBody => Color::BLUE,
            Self::WaterProbe => Color::rgb(90, 170, 255),
            Self::Room => Color::rgb(220, 170, 90),
            Self::AmbientPost => Color::rgb(120, 230, 180),
            Self::AmbientWalk => Color::rgb(70, 190, 140),
            Self::Effect => Color::rgb(255, 160, 60),
        }
    }
}

/// The color a selected object's marks are drawn in, over everything.
pub const SELECTED: Color = Color::WHITE;

/// One object of a zone (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneObject {
    pub kind: ObjectKind,
    /// Where it is in the document, by its key.
    pub path: PropertyPath,
    /// Its key in its list: its ID, or its name.
    pub key: String,
    /// Where it is in its list.
    pub index: usize,
    /// The points a pick finds it by, in the zone's space: none for an object with no place. The first is where
    /// it is.
    pub handles: Vec<Vec3>,
    /// What marks it.
    pub shapes: Vec<Shape>,
}

impl ZoneObject {
    /// Where it is: its first handle, if it has a place.
    #[must_use]
    pub fn at(&self) -> Option<Vec3> {
        self.handles.first().copied()
    }
}

/// Every object of a zone document (see the [module docs](self)).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoneObjects {
    /// Each shared, so a list that one edit changed copies the others' places, not the objects (M6 T12).
    pub objects: Vec<Arc<ZoneObject>>,
    /// The zone's grid's side, in metres, which the pick index is cut along.
    pub cell_size: f32,
}

impl ZoneObject {
    /// The object of `kind` at `index` of its list in `document`, if there's one there: a water body that names its
    /// own probe has no probe placed over it. Its handles and marks are what `document` says now, so an entry that
    /// moved is made again alone ([`ZoneObjects::remake`]).
    #[must_use]
    pub fn of(document: &ZoneDocument, kind: ObjectKind, index: usize) -> Option<Self> {
        let (key, handles, shapes): (&str, Vec<Vec3>, Vec<Shape>) = match kind {
            ObjectKind::Placement => {
                let placement = document.placements.get(index)?;
                (&placement.id, vec![Vec3::from(placement.at)], Vec::new())
            }
            ObjectKind::Instance => {
                let instance = document.instances.get(index)?;
                let at = Vec3::from(instance.at);
                let mark = Shape::OrientedBox {
                    center: at,
                    half_extents: Vec3::splat(POINT_SIZE),
                    rotation: instance.orientation(),
                };
                (&instance.id, vec![at], vec![mark])
            }
            ObjectKind::Light => {
                let light = document.lights.get(index)?;
                let at = Vec3::from(light.position);
                let mut shapes = vec![Shape::Sphere { center: at, radius: POINT_SIZE }];
                match light.shape {
                    LightShape::Point => {
                        shapes.push(Shape::Circle { center: at, normal: Vec3::Y, radius: light.range });
                    }
                    LightShape::Spot { direction, .. } => {
                        let along = Vec3::from(direction).normalize_or(Vec3::NEG_Y);
                        shapes.push(Shape::Arrow { from: at, to: at + along * light.range.min(2.0) });
                    }
                }
                (&light.id, vec![at], shapes)
            }
            ObjectKind::ReflectionProbe => {
                let probe = document.reflections.get(index)?;
                let at = Vec3::from(probe.position);
                (&probe.name, vec![at], vec![probe_mark(at)])
            }
            ObjectKind::ReflectionBox => {
                let probe = document.reflections.get(index)?;
                let (min, max) = (Vec3::from(probe.parallax.min), Vec3::from(probe.parallax.max));
                (&probe.name, vec![box_top(min, max)], vec![Shape::Aabb { min, max }])
            }
            ObjectKind::Trigger => {
                let trigger = document.triggers.get(index)?;
                let at = Vec3::from(trigger.position);
                (&trigger.name, vec![at], vec![volume(at, &trigger.volume)])
            }
            ObjectKind::Checkpoint => {
                let checkpoint = document.checkpoints.get(index)?;
                let at = Vec3::from(checkpoint.position);
                (
                    &checkpoint.name,
                    vec![at],
                    vec![volume(at, &checkpoint.volume), facing(at, checkpoint.yaw_degrees)],
                )
            }
            ObjectKind::Spawner => {
                let spawner = document.spawners.get(index)?;
                let at = Vec3::from(spawner.position);
                let feet = Shape::Circle { center: at, normal: Vec3::Y, radius: 0.4 };
                (&spawner.name, vec![at], vec![feet, facing(at, spawner.yaw_degrees)])
            }
            ObjectKind::Spline => {
                let spline = document.splines.get(index)?;
                let points: Vec<Vec3> = spline.points.iter().copied().map(Vec3::from).collect();
                let shapes = polyline(&points, spline.closed);
                (&spline.name, points, shapes)
            }
            ObjectKind::Exit => {
                let exit = document.exits.get(index)?;
                // Its door: the trigger raising its name.
                match document.triggers.iter().find(|trigger| trigger.event == exit.name) {
                    None => (&exit.name, Vec::new(), Vec::new()),
                    Some(door) => {
                        let at = Vec3::from(door.position);
                        let top = match door.volume {
                            Volume::Box { half_extents } => half_extents[1],
                            Volume::Sphere { radius } => radius,
                        };
                        let sign = at + Vec3::Y * (top + EXIT_LIFT);
                        (&exit.name, vec![sign], vec![Shape::Arrow { from: at, to: sign }, probe_mark(sign)])
                    }
                }
            }
            ObjectKind::AtmosphereVolume => {
                let placed = document.volumes.get(index)?;
                let at = Vec3::from(placed.position);
                (&placed.id, vec![at], zone_shape(at, &placed.shape))
            }
            ObjectKind::WeatherRegion => {
                let region = document.weather_plan.as_ref()?.regions.get(index)?;
                let at = Vec3::from(region.position);
                (&region.name, vec![at], zone_shape(at, &region.shape))
            }
            ObjectKind::WindVolume => {
                let placed = document.wind_volumes.get(index)?;
                let at = Vec3::from(placed.position);
                let mut shapes = zone_shape(at, &placed.shape);
                if let ZoneShape::Sphere { radius } = placed.shape {
                    shapes.extend(air(at, radius * WIND_MARK, &placed.kind));
                }
                (&placed.id, vec![at], shapes)
            }
            ObjectKind::WaterBody => {
                let body = document.water.get(index)?;
                let (handles, closed) = match &body.shape {
                    WaterShape::Lake { outline, height } => {
                        (outline.iter().map(|&[x, z]| Vec3::new(x, *height, z)).collect(), true)
                    }
                    WaterShape::River { points } => {
                        (points.iter().map(|point| Vec3::from(point.at)).collect(), false)
                    }
                    WaterShape::Ocean { .. } => (Vec::new(), false),
                };
                let shapes = polyline(&handles, closed);
                (&body.name, handles, shapes)
            }
            ObjectKind::WaterProbe => {
                let body = document.water.get(index)?;
                let probe = body.placed_probe()?;
                let at = Vec3::from(probe.position);
                let (min, max) = (Vec3::from(probe.parallax.min), Vec3::from(probe.parallax.max));
                (&body.name, vec![at], vec![probe_mark(at), Shape::Aabb { min, max }])
            }
            ObjectKind::Room => {
                let room = document.rooms.get(index)?;
                let at = Vec3::from(room.position);
                (&room.name, vec![at], vec![volume(at, &room.volume)])
            }
            ObjectKind::AmbientPost => {
                let post = document.ambient.as_ref()?.posts.get(index)?;
                let at = Vec3::from(post.position);
                let feet = Shape::Circle { center: at, normal: Vec3::Y, radius: 0.3 };
                (&post.name, vec![at], vec![feet, facing(at, post.yaw_degrees)])
            }
            ObjectKind::AmbientWalk => {
                let walk = document.ambient.as_ref()?.walks.get(index)?;
                let points: Vec<Vec3> = walk.points.iter().copied().map(Vec3::from).collect();
                let shapes = polyline(&points, walk.closed);
                (&walk.name, points, shapes)
            }
            ObjectKind::Effect => {
                let placed = document.effects.get(index)?;
                let at = Vec3::from(placed.position);
                // A ball where it emits, and its up, which its orientation turns.
                let up = placed.orientation() * Vec3::Y;
                let shapes = vec![
                    Shape::Sphere { center: at, radius: POINT_SIZE },
                    Shape::Arrow { from: at, to: at + up },
                ];
                (&placed.id, vec![at], shapes)
            }
        };
        // A place that isn't a number is no place: the zone's checks refuse it, and nothing can be shown there.
        let (handles, shapes) = if handles.iter().all(|handle| handle.is_finite()) {
            (handles, shapes)
        } else {
            Default::default()
        };
        Some(Self { kind, path: keyed(kind, key), key: key.to_owned(), index, handles, shapes })
    }
}

impl ObjectKind {
    /// How many entries of its list `document` has: where its objects can be.
    #[must_use]
    pub fn entries(self, document: &ZoneDocument) -> usize {
        match self {
            Self::Placement => document.placements.len(),
            Self::Instance => document.instances.len(),
            Self::Light => document.lights.len(),
            Self::ReflectionProbe | Self::ReflectionBox => document.reflections.len(),
            Self::Trigger => document.triggers.len(),
            Self::Checkpoint => document.checkpoints.len(),
            Self::Spawner => document.spawners.len(),
            Self::Spline => document.splines.len(),
            Self::Exit => document.exits.len(),
            Self::AtmosphereVolume => document.volumes.len(),
            Self::WeatherRegion => document.weather_plan.as_ref().map_or(0, |plan| plan.regions.len()),
            Self::WindVolume => document.wind_volumes.len(),
            Self::WaterBody | Self::WaterProbe => document.water.len(),
            Self::Room => document.rooms.len(),
            Self::AmbientPost => document.ambient.as_ref().map_or(0, |ambient| ambient.posts.len()),
            Self::AmbientWalk => document.ambient.as_ref().map_or(0, |ambient| ambient.walks.len()),
            Self::Effect => document.effects.len(),
        }
    }
}

impl ZoneObjects {
    /// `objects` on a grid of `cell_size`: a test's, made by hand.
    #[must_use]
    pub fn new(objects: impl IntoIterator<Item = ZoneObject>, cell_size: f32) -> Self {
        Self { objects: objects.into_iter().map(Arc::new).collect(), cell_size }
    }

    /// The objects of `document`, kind by kind in [`ObjectKind::ALL`]'s order.
    #[must_use]
    pub fn of(document: &ZoneDocument) -> Self {
        let objects = ObjectKind::ALL
            .into_iter()
            .flat_map(|kind| {
                (0..kind.entries(document)).filter_map(move |index| ZoneObject::of(document, kind, index))
            })
            .map(Arc::new)
            .collect();
        Self { objects, cell_size: document.grid.cell_size }
    }

    /// Makes again from `document` those of `places` (each an object's place among them), as an edit that moved
    /// them left them, keeping the rest: an edit that moves one object makes only it, not the zone's thousands
    /// (M6 T12). Says whether it could: `false`, with nothing changed, if the edit took one out of its place, left
    /// another object there or changed how many handles it has, which only making them all answers for.
    #[must_use]
    pub fn remake(&mut self, document: &ZoneDocument, places: &[usize]) -> bool {
        let mut made = Vec::with_capacity(places.len());
        for &place in places {
            let Some(was) = self.objects.get(place) else { return false };
            let now = ZoneObject::of(document, was.kind, was.index)
                .filter(|now| now.path == was.path && now.handles.len() == was.handles.len());
            let Some(now) = now else { return false };
            made.push((place, now));
        }
        for (place, now) in made {
            self.objects[place] = Arc::new(now);
        }
        true
    }

    /// The object at `path`, if it's one.
    #[must_use]
    pub fn find(&self, path: &PropertyPath) -> Option<usize> {
        self.objects.iter().position(|object| object.path == *path)
    }

    /// Draws every object's marks through debug draw: those in `selected`, indices sorted, first and over
    /// everything in [`SELECTED`], so a zone with more marks than debug draw keeps loses others' rather than theirs.
    /// With a `view`, only the marks some of which it shows are drawn (M6 T12), so a district draws what's in view
    /// rather than its every mark, and debug draw's room goes to those. Says how many marks it drew.
    pub fn draw(&self, selected: &[usize], view: Option<&Frustum>) -> usize {
        if !dd::enabled() {
            return 0;
        }
        let shown = |shape: &Shape| view.is_none_or(|view| view.shows(shape));
        let mut drawn = 0;
        for object in selected.iter().filter_map(|&at| self.objects.get(at)) {
            for shape in object.shapes.iter().filter(|shape| shown(shape)) {
                dd::shape(*shape, Style::new(SELECTED).on_top());
                drawn += 1;
            }
        }
        for (index, object) in self.objects.iter().enumerate() {
            if selected.binary_search(&index).is_ok() {
                continue;
            }
            for shape in object.shapes.iter().filter(|shape| shown(shape)) {
                dd::shape(*shape, Style::new(object.kind.color()));
                drawn += 1;
            }
        }
        drawn
    }

    /// How many marks it draws.
    #[must_use]
    pub fn shapes(&self) -> usize {
        self.objects.iter().map(|object| object.shapes.len()).sum()
    }
}

/// What a view shows, as the six planes about it (M6 T12): marks and overlays are drawn only where some of them
/// shows, each tested by a ball about it, so one drawn may still lie just outside, never one left out inside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum {
    /// Each plane's normal, pointing in, and its distance, normalized: a point is inside where all are 0 or more.
    planes: [Vec4; 6],
}

impl Frustum {
    /// The view of `view_projection`, a camera's (depth from 0 at the near plane to 1 at the far, as wgpu's).
    #[must_use]
    pub fn of(view_projection: Mat4) -> Self {
        let row = |at: usize| view_projection.row(at);
        let planes =
            [row(3) + row(0), row(3) - row(0), row(3) + row(1), row(3) - row(1), row(2), row(3) - row(2)]
                .map(|plane| plane / plane.truncate().length().max(f32::MIN_POSITIVE));
        Self { planes }
    }

    /// Whether any of the ball about `center` of `radius` may show.
    #[must_use]
    pub fn holds(&self, center: Vec3, radius: f32) -> bool {
        // A ball that isn't numbers can't be placed: drawn, as before, and debug draw drops it.
        if !center.is_finite() || !radius.is_finite() {
            return true;
        }
        self.planes.iter().all(|plane| plane.truncate().dot(center) + plane.w >= -radius)
    }

    /// Whether any of `shape` may show.
    #[must_use]
    pub fn shows(&self, shape: &Shape) -> bool {
        let (center, radius) = ball(shape);
        self.holds(center, radius)
    }
}

/// A ball every line of `shape` lies in.
#[must_use]
pub fn ball(shape: &Shape) -> (Vec3, f32) {
    match *shape {
        // An arrow's head is a share of its length about its tip, inside the ball over the whole.
        Shape::Line { from, to } | Shape::Arrow { from, to } => ((from + to) * 0.5, from.distance(to) * 0.5),
        Shape::Aabb { min, max } => ((min + max) * 0.5, min.distance(max) * 0.5),
        Shape::OrientedBox { center, half_extents, .. } => (center, half_extents.length()),
        Shape::Sphere { center, radius } | Shape::Circle { center, radius, .. } => (center, radius.abs()),
        Shape::Capsule { from, to, radius } => ((from + to) * 0.5, from.distance(to) * 0.5 + radius.abs()),
        Shape::Axes { position, length, .. } => (position, length.abs()),
    }
}

/// The path of the entry of `kind`'s list called `key`, or of its part that `kind` is.
#[must_use]
pub fn keyed(kind: ObjectKind, key: &str) -> PropertyPath {
    let field = |name: &str| Step::Field(name.to_owned());
    let within = |section: &str, list: &str| {
        PropertyPath::root().join(field(section)).join(Step::Some).join(field(list))
    };
    let list = match kind {
        ObjectKind::WeatherRegion => within("weather_plan", "regions"),
        ObjectKind::AmbientPost => within("ambient", "posts"),
        ObjectKind::AmbientWalk => within("ambient", "walks"),
        _ => PropertyPath::root().join(field(kind.list())),
    };
    let entry = list.join(Step::Key(key.to_owned()));
    match kind {
        ObjectKind::ReflectionBox => entry.join(field("parallax")),
        ObjectKind::WaterProbe => entry.join(field("probe")),
        _ => entry,
    }
}

/// A probe's mark: a ball.
const fn probe_mark(at: Vec3) -> Shape {
    Shape::Sphere { center: at, radius: POINT_SIZE }
}

/// The middle of a box's top, where a pick finds it: its middle is often its probe's place.
fn box_top(min: Vec3, max: Vec3) -> Vec3 {
    Vec3::new((min.x + max.x) * 0.5, max.y, (min.z + max.z) * 0.5)
}

/// An arrow along the ground from `at`, `yaw` degrees about +Y from +Z.
fn facing(at: Vec3, yaw: f32) -> Shape {
    let along = Quat::from_rotation_y(yaw.to_radians()) * Vec3::Z;
    Shape::Arrow { from: at, to: at + along }
}

/// A trigger's, a checkpoint's or a room's volume about `at`.
fn volume(at: Vec3, volume: &Volume) -> Shape {
    match *volume {
        Volume::Box { half_extents } => {
            let half = Vec3::from(half_extents);
            Shape::Aabb { min: at - half, max: at + half }
        }
        Volume::Sphere { radius } => Shape::Sphere { center: at, radius },
    }
}

/// A [`ZoneShape`] about `at`: an ellipsoid as its three principal ellipses.
fn zone_shape(at: Vec3, shape: &ZoneShape) -> Vec<Shape> {
    match *shape {
        ZoneShape::Sphere { radius } => vec![Shape::Sphere { center: at, radius }],
        ZoneShape::Box { half_extents, yaw } => vec![Shape::OrientedBox {
            center: at,
            half_extents: Vec3::from(half_extents),
            rotation: Quat::from_rotation_y(yaw.to_radians()),
        }],
        ZoneShape::Ellipsoid { radii: [x, y, z], yaw } => {
            let turn = Quat::from_rotation_y(yaw.to_radians());
            let (x, y, z) = (Vec3::X * x, Vec3::Y * y, Vec3::Z * z);
            [(x, y), (y, z), (z, x)]
                .into_iter()
                .flat_map(|(a, b)| {
                    let point = move |step: usize| {
                        let angle = step as f32 / ELLIPSE_SEGMENTS as f32 * TAU;
                        at + turn * (a * angle.cos() + b * angle.sin())
                    };
                    (0..ELLIPSE_SEGMENTS)
                        .map(move |step| Shape::Line { from: point(step), to: point(step + 1) })
                })
                .collect()
        }
    }
}

/// What a wind volume's air does, drawn about its centre `at` to `reach` (M6 Y1b): a draught's arrow downwind, a
/// vortex's ring about its axis with an arrow up the axis (a sink's ring lies flat, with none), and a burst's four
/// arrows outward along the ground (inward if it draws in). Only directions: what the strengths are is the
/// Properties pane's to show.
fn air(at: Vec3, reach: f32, kind: &WindKind) -> Vec<Shape> {
    match *kind {
        WindKind::Directional { velocity } => {
            let along = Vec3::from(velocity).normalize_or_zero();
            vec![Shape::Arrow { from: at - along * reach, to: at + along * reach }]
        }
        WindKind::Vortex { axis, .. } => {
            let axis = Vec3::from(axis).normalize_or_zero();
            let normal = if axis == Vec3::ZERO { Vec3::Y } else { axis };
            let mut shapes = vec![Shape::Circle { center: at, normal, radius: reach }];
            if axis != Vec3::ZERO {
                shapes.push(Shape::Arrow { from: at, to: at + axis * reach });
            }
            shapes
        }
        WindKind::Burst { speed } => {
            let (near, far) = if speed < 0.0 { (reach, reach * 0.4) } else { (reach * 0.4, reach) };
            [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z]
                .into_iter()
                .map(|out| Shape::Arrow { from: at + out * near, to: at + out * far })
                .collect()
        }
    }
}

/// Lines from point to point, and back to the first if it's `closed`.
fn polyline(points: &[Vec3], closed: bool) -> Vec<Shape> {
    let mut shapes: Vec<Shape> =
        points.windows(2).map(|pair| Shape::Line { from: pair[0], to: pair[1] }).collect();
    if closed
        && let (Some(&first), Some(&last)) = (points.first(), points.last())
        && points.len() > 2
    {
        shapes.push(Shape::Line { from: last, to: first });
    }
    shapes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of each kind, apart from one another.
    const EVERY_KIND: &str = include_str!("../tests/zones/every_kind.zone.ron");

    fn every_kind() -> ZoneDocument {
        ZoneDocument::from_ron(EVERY_KIND).expect("reads")
    }

    /// A view's frustum holds what any of may show, and the marks drawn are those of the objects it holds (M6 T12):
    /// the same with no view as before.
    #[test]
    fn marks_out_of_view_are_not_drawn() {
        use sapphire_math::glam::camera::rh::proj::directx::orthographic;
        use sapphire_math::glam::camera::rh::view::look_at_mat4;

        // A camera straight down from 50 m over the origin, looking over a square 20 m a side, depth 1 to 100 m.
        let view = orthographic(-10.0, 10.0, -10.0, 10.0, 1.0, 100.0)
            * look_at_mat4(Vec3::new(0.0, 50.0, 0.0), Vec3::ZERO, Vec3::Z);
        let frustum = Frustum::of(view);
        assert!(frustum.holds(Vec3::ZERO, 0.1));
        assert!(!frustum.holds(Vec3::new(30.0, 0.0, 0.0), 1.0));
        assert!(frustum.holds(Vec3::new(10.5, 0.0, 0.0), 1.0), "over the edge");
        assert!(!frustum.holds(Vec3::new(0.0, 60.0, 0.0), 1.0), "behind the camera");
        let _turn = crate::overlay::debug_draw_turn();
        dd::set_enabled(true);
        let objects = ZoneObjects::of(&every_kind());
        let all = objects.draw(&[], None);
        let shown = objects.draw(&[], Some(&frustum));
        let nowhere = Frustum::of(orthographic(1000.0, 1001.0, 1000.0, 1001.0, 1.0, 2.0));
        let none = objects.draw(&[], Some(&nowhere));
        let mut list = dd::DebugDrawList::default();
        dd::Collector::new().collect(0.0, &mut list);
        dd::set_enabled(false);
        let held =
            objects.objects.iter().flat_map(|object| &object.shapes).filter(|shape| frustum.shows(shape));
        assert_eq!(shown, held.count());
        assert!(all > 0 && none == 0, "{all} {none}");
        assert!(shown <= all);
    }

    #[test]
    fn every_kind_is_an_object_at_its_keyed_path() {
        let objects = ZoneObjects::of(&every_kind());
        let kinds: Vec<ObjectKind> = objects.objects.iter().map(|object| object.kind).collect();
        assert_eq!(kinds, ObjectKind::ALL, "one of each, in the pane's order");
        let paths: Vec<String> = objects.objects.iter().map(|object| object.path.to_string()).collect();
        assert_eq!(
            paths,
            [
                r#"placements["post"]"#,
                r#"instances["crate"]"#,
                r#"lights["lamp"]"#,
                r#"reflections["hall"]"#,
                r#"reflections["hall"].parallax"#,
                r#"triggers["door"]"#,
                r#"checkpoints["start"]"#,
                r#"spawners["player_start"]"#,
                r#"splines["rail"]"#,
                r#"exits["door"]"#,
                r#"volumes["haze"]"#,
                r#"weather_plan?.regions["drizzle"]"#,
                r#"wind_volumes["gust"]"#,
                r#"water["pond"]"#,
                r#"water["pond"].probe"#,
                r#"rooms["cellar"]"#,
                r#"ambient?.posts["well"]"#,
                r#"ambient?.walks["lap"]"#,
                r#"effects["embers"]"#,
            ]
        );
        for object in &objects.objects {
            let shapes = object.shapes.len();
            assert!(object.kind == ObjectKind::Placement || shapes > 0, "{:?} is marked", object.kind);
        }
    }

    #[test]
    fn a_lake_is_picked_by_its_outline_and_the_sea_has_no_place() {
        let mut document = every_kind();
        let pond = document.water[0].clone();
        document.water.push(sapphire_zone::WaterBody {
            name: "sea".to_owned(),
            shape: WaterShape::Ocean { height: -1.0 },
            probe: None,
            ..pond
        });
        let objects = ZoneObjects::of(&document);
        let lake = &objects.objects[objects.find(&keyed(ObjectKind::WaterBody, "pond")).expect("the pond")];
        assert_eq!(lake.handles.len(), 4, "each corner of its outline");
        assert_eq!(lake.shapes.len(), 4, "and the outline, closed");
        let sea = &objects.objects[objects.find(&keyed(ObjectKind::WaterBody, "sea")).expect("listed")];
        assert!(sea.handles.is_empty() && sea.shapes.is_empty(), "with no place or mark");
        assert!(objects.find(&keyed(ObjectKind::WaterProbe, "sea")).is_none(), "the sea reflects the sky");
    }

    #[test]
    fn an_exit_without_a_door_has_no_place() {
        let mut document = every_kind();
        document.triggers[0].event = "something else".to_owned();
        let objects = ZoneObjects::of(&document);
        let exit = &objects.objects[objects.find(&keyed(ObjectKind::Exit, "door")).expect("listed")];
        assert_eq!(exit.at(), None, "with no place");
        assert!(objects.find(&keyed(ObjectKind::Trigger, "door")).is_some());
    }

    /// A wind volume (M6 Y1b) is picked at its centre and drawn as its sphere with what its air does: a draught's
    /// arrow downwind, a vortex's ring about its axis and the axis's arrow, a burst's four arrows outward.
    #[test]
    fn a_wind_volume_is_its_sphere_and_its_air() {
        let mut document = every_kind();
        let gust = document.wind_volumes[0].clone();
        let at = Vec3::from(gust.position);
        let objects = ZoneObjects::of(&document);
        let object = &objects.objects[objects.find(&keyed(ObjectKind::WindVolume, "gust")).expect("listed")];
        assert_eq!(object.at(), Some(at));
        let ZoneShape::Sphere { radius } = gust.shape else { panic!("a sphere") };
        assert_eq!(object.shapes[0], Shape::Sphere { center: at, radius });
        let WindKind::Directional { velocity } = gust.kind else { panic!("a draught") };
        let along = Vec3::from(velocity).normalize();
        let Shape::Arrow { from, to } = object.shapes[1] else { panic!("an arrow") };
        assert!((to - from).normalize().abs_diff_eq(along, 1e-6), "downwind");
        assert_eq!(object.shapes.len(), 2);

        let kinds = [
            WindKind::Vortex { axis: [0.0, 2.0, 0.0], speed: 2.0, inflow: 0.0 },
            WindKind::Vortex { axis: [0.0; 3], speed: 0.0, inflow: 1.0 },
            WindKind::Burst { speed: 1.5 },
        ];
        document.wind_volumes = kinds
            .iter()
            .enumerate()
            .map(|(index, &kind)| sapphire_zone::ZoneWindVolume {
                id: format!("air-{index}"),
                name: format!("air_{index}"),
                kind,
                ..gust.clone()
            })
            .collect();
        let objects = ZoneObjects::of(&document);
        let marks = |key: &str| {
            &objects.objects[objects.find(&keyed(ObjectKind::WindVolume, key)).expect("there")].shapes
        };
        let reach = radius * WIND_MARK;
        assert_eq!(
            marks("air-0")[1..],
            [
                Shape::Circle { center: at, normal: Vec3::Y, radius: reach },
                Shape::Arrow { from: at, to: at + Vec3::Y * reach },
            ],
            "a vortex turns about its axis"
        );
        assert_eq!(
            marks("air-1")[1..],
            [Shape::Circle { center: at, normal: Vec3::Y, radius: reach }],
            "a sink has no axis"
        );
        let burst = &marks("air-2")[1..];
        assert_eq!(burst.len(), 4);
        for shape in burst {
            let Shape::Arrow { from, to } = *shape else { panic!("arrows") };
            assert!((to - at).length() > (from - at).length(), "outward");
        }
    }
}
